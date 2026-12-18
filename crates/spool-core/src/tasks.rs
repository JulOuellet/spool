use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct TaskId(pub i64);

// Must match the CHECK constraint on tasks.status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Status {
    Open,
    Done,
    Archived,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Task {
    pub id: TaskId,
    // `ref` is a Rust keyword, so the field cannot share the column's name.
    #[sqlx(rename = "ref")]
    pub reference: Option<String>,
    pub title: String,
    pub link: Option<String>,
    pub status: Status,
    pub start_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
    /// The folder the task's work happens in, where its manager runs.
    pub dir: Option<String>,
    /// Its place in the user's order of all tasks, counted from 1.
    pub position: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct NewTask {
    pub title: String,
    pub reference: Option<String>,
    pub link: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub due_date: Option<NaiveDate>,
    pub dir: Option<String>,
}

/// What to change in a task. `None` leaves a field as it is; for the fields that
/// can be empty, `Some(None)` clears them.
#[derive(Debug, Clone, Default)]
pub struct TaskEdit {
    pub title: Option<String>,
    pub reference: Option<Option<String>>,
    pub link: Option<Option<String>>,
    pub start_date: Option<NaiveDate>,
    pub due_date: Option<Option<NaiveDate>>,
}

#[derive(Clone)]
pub struct TaskService {
    pool: SqlitePool,
}

impl TaskService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // `today` is the caller's local date; it is the start date when none is given.
    pub async fn create(&self, new: NewTask, today: NaiveDate) -> Result<Task> {
        let title = new.title.trim();
        if title.is_empty() {
            return Err(Error::EmptyTitle);
        }
        let reference = non_blank(new.reference.as_deref());
        let link = non_blank(new.link.as_deref());
        let start_date = new.start_date.unwrap_or(today);
        if new.due_date.is_some_and(|due| due < start_date) {
            return Err(Error::DueBeforeStart);
        }

        let dir = non_blank(new.dir.as_deref());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut task = insert(&mut tx, reference, title, link, start_date, new.due_date)
            .await
            .map_err(|err| match (&err, reference) {
                (sqlx::Error::Database(db), Some(reference)) if db.is_unique_violation() => {
                    Error::DuplicateRef(reference.to_owned())
                }
                _ => Error::from(err),
            })?;
        if dir.is_some() {
            task = update_dir(&mut tx, task.id, dir).await?;
        }
        tx.commit().await?;
        Ok(task)
    }

    /// The tasks in the user's order.
    pub async fn list(&self, include_archived: bool) -> Result<Vec<Task>> {
        let mut conn = self.pool.acquire().await?;
        Ok(list_in_order(&mut conn, include_archived).await?)
    }

    // In the methods below, `task` names a task by ref or by id.

    pub async fn find(&self, task: &str) -> Result<Task> {
        let mut conn = self.pool.acquire().await?;
        let id = require_id(&mut conn, task).await?;
        Ok(get(&mut conn, id).await?)
    }

    pub async fn edit(&self, task: &str, edit: TaskEdit) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        let mut task = get(&mut tx, id).await?;

        if let Some(title) = edit.title {
            task.title = title.trim().to_owned();
        }
        if let Some(reference) = edit.reference {
            task.reference = non_blank(reference.as_deref()).map(str::to_owned);
        }
        if let Some(link) = edit.link {
            task.link = non_blank(link.as_deref()).map(str::to_owned);
        }
        task.start_date = edit.start_date.unwrap_or(task.start_date);
        task.due_date = edit.due_date.unwrap_or(task.due_date);

        if task.title.is_empty() {
            return Err(Error::EmptyTitle);
        }
        if task.due_date.is_some_and(|due| due < task.start_date) {
            return Err(Error::DueBeforeStart);
        }

        let task = update(&mut tx, &task)
            .await
            .map_err(|err| match (&err, &task.reference) {
                (sqlx::Error::Database(db), Some(reference)) if db.is_unique_violation() => {
                    Error::DuplicateRef(reference.clone())
                }
                _ => Error::from(err),
            })?;
        tx.commit().await?;
        Ok(task)
    }

    /// Sets or clears the task's folder. Whether it exists is the caller's concern.
    pub async fn set_dir(&self, task: &str, dir: Option<&str>) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        let task = update_dir(&mut tx, id, non_blank(dir)).await?;
        tx.commit().await?;
        Ok(task)
    }

    pub async fn set_status(&self, task: &str, status: Status) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        let task = update_status(&mut tx, id, status).await?;
        tx.commit().await?;
        Ok(task)
    }

    pub async fn set_due_date(&self, task: &str, due_date: Option<NaiveDate>) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        let start_date = get(&mut tx, id).await?.start_date;
        if due_date.is_some_and(|due| due < start_date) {
            return Err(Error::DueBeforeStart);
        }
        let task = update_due_date(&mut tx, id, due_date).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// Moves a task to `position` in the user's order, counted from 1 among all tasks,
    /// archived ones included; past the end means the end.
    pub async fn move_to(&self, task: &str, position: usize) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        let mut ids = ids_in_order(&mut tx).await?;
        ids.retain(|other| *other != id);
        ids.insert(position.saturating_sub(1).min(ids.len()), id);
        renumber(&mut tx, &ids).await?;
        let task = get(&mut tx, id).await?;
        tx.commit().await?;
        Ok(task)
    }

    // Also deletes the task's items.
    pub async fn delete(&self, task: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = require_id(&mut tx, task).await?;
        delete(&mut tx, id).await?;
        let left = ids_in_order(&mut tx).await?;
        renumber(&mut tx, &left).await?;
        tx.commit().await?;
        Ok(())
    }
}

pub(crate) async fn require_id(conn: &mut SqliteConnection, selector: &str) -> Result<TaskId> {
    find_id(conn, selector.trim())
        .await?
        .ok_or_else(|| Error::TaskNotFound(selector.to_owned()))
}

fn non_blank(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

async fn list_in_order(
    conn: &mut SqliteConnection,
    include_archived: bool,
) -> sqlx::Result<Vec<Task>> {
    sqlx::query_as("SELECT * FROM tasks WHERE status != 'archived' OR ? ORDER BY position")
        .bind(include_archived)
        .fetch_all(conn)
        .await
}

async fn ids_in_order(conn: &mut SqliteConnection) -> sqlx::Result<Vec<TaskId>> {
    sqlx::query_scalar("SELECT id FROM tasks ORDER BY position")
        .fetch_all(conn)
        .await
}

// Rewrites positions as 1, 2, 3... in the given order, which must name every task.
async fn renumber(conn: &mut SqliteConnection, ids: &[TaskId]) -> sqlx::Result<()> {
    for (index, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE tasks SET position = ? WHERE id = ?")
            .bind(index as i64 + 1)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn get(conn: &mut SqliteConnection, id: TaskId) -> sqlx::Result<Task> {
    sqlx::query_as("SELECT * FROM tasks WHERE id = ?")
        .bind(id)
        .fetch_one(conn)
        .await
}

async fn update(conn: &mut SqliteConnection, task: &Task) -> sqlx::Result<Task> {
    sqlx::query_as(
        "UPDATE tasks SET title = ?, ref = ?, link = ?, start_date = ?, due_date = ?, \
         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ? RETURNING *",
    )
    .bind(&task.title)
    .bind(&task.reference)
    .bind(&task.link)
    .bind(task.start_date)
    .bind(task.due_date)
    .bind(task.id)
    .fetch_one(conn)
    .await
}

async fn update_status(
    conn: &mut SqliteConnection,
    id: TaskId,
    status: Status,
) -> sqlx::Result<Task> {
    sqlx::query_as(
        "UPDATE tasks SET status = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? RETURNING *",
    )
    .bind(status)
    .bind(id)
    .fetch_one(conn)
    .await
}

async fn update_due_date(
    conn: &mut SqliteConnection,
    id: TaskId,
    due_date: Option<NaiveDate>,
) -> sqlx::Result<Task> {
    sqlx::query_as(
        "UPDATE tasks SET due_date = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? RETURNING *",
    )
    .bind(due_date)
    .bind(id)
    .fetch_one(conn)
    .await
}

async fn update_dir(
    conn: &mut SqliteConnection,
    id: TaskId,
    dir: Option<&str>,
) -> sqlx::Result<Task> {
    sqlx::query_as(
        "UPDATE tasks SET dir = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? RETURNING *",
    )
    .bind(dir)
    .bind(id)
    .fetch_one(conn)
    .await
}

async fn delete(conn: &mut SqliteConnection, id: TaskId) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM tasks WHERE id = ?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

// A task is named by its ref, or by its id when no ref matches.
async fn find_id(conn: &mut SqliteConnection, selector: &str) -> sqlx::Result<Option<TaskId>> {
    let by_ref = sqlx::query_scalar("SELECT id FROM tasks WHERE ref = ?")
        .bind(selector)
        .fetch_optional(&mut *conn)
        .await?;
    if by_ref.is_some() {
        return Ok(by_ref);
    }

    match selector.parse::<i64>() {
        Ok(id) => {
            sqlx::query_scalar("SELECT id FROM tasks WHERE id = ?")
                .bind(id)
                .fetch_optional(conn)
                .await
        }
        Err(_) => Ok(None),
    }
}

async fn insert(
    conn: &mut SqliteConnection,
    reference: Option<&str>,
    title: &str,
    link: Option<&str>,
    start_date: NaiveDate,
    due_date: Option<NaiveDate>,
) -> sqlx::Result<Task> {
    sqlx::query_as(
        "INSERT INTO tasks (ref, title, link, start_date, due_date, position) \
         VALUES (?, ?, ?, ?, ?, (SELECT count(*) + 1 FROM tasks)) RETURNING *",
    )
    .bind(reference)
    .bind(title)
    .bind(link)
    .bind(start_date)
    .bind(due_date)
    .fetch_one(conn)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[tokio::test]
    async fn insert_returns_the_stored_task() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();

        let task = insert(
            &mut conn,
            Some("DATA-123"),
            "Customer export pipeline",
            None,
            day(2026, 12, 8),
            Some(day(2026, 12, 21)),
        )
        .await
        .unwrap();

        assert_eq!(task.id, TaskId(1));
        assert_eq!(task.reference.as_deref(), Some("DATA-123"));
        assert_eq!(task.title, "Customer export pipeline");
        assert_eq!(task.link, None);
        assert_eq!(task.status, Status::Open);
        assert_eq!(task.start_date, day(2026, 12, 8));
        assert_eq!(task.due_date, Some(day(2026, 12, 21)));
    }

    #[tokio::test]
    async fn insert_rejects_a_duplicate_ref_but_allows_several_without_one() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let start = day(2026, 12, 8);

        insert(&mut conn, Some("DATA-123"), "first", None, start, None)
            .await
            .unwrap();
        insert(&mut conn, None, "no ref", None, start, None)
            .await
            .unwrap();
        insert(&mut conn, None, "no ref either", None, start, None)
            .await
            .unwrap();

        let duplicate = insert(&mut conn, Some("DATA-123"), "second", None, start, None).await;

        assert!(duplicate.is_err());
    }

    #[tokio::test]
    async fn a_task_keeps_its_folder_until_it_is_cleared() {
        let service = TaskService::new(crate::db::test_pool().await);
        let new = NewTask {
            dir: Some(" /home/me/export ".to_owned()),
            ..titled("with a folder")
        };

        let task = service.create(new, day(2026, 12, 9)).await.unwrap();
        assert_eq!(task.dir.as_deref(), Some("/home/me/export"));

        let moved = service.set_dir("1", Some("/srv/export")).await.unwrap();
        assert_eq!(moved.dir.as_deref(), Some("/srv/export"));
        assert_eq!(service.find("1").await.unwrap().dir, moved.dir);

        let cleared = service.set_dir("1", None).await.unwrap();
        assert_eq!(cleared.dir, None);
    }

    #[tokio::test]
    async fn edit_changes_only_what_it_names() {
        let service = TaskService::new(crate::db::test_pool().await);
        let new = NewTask {
            reference: Some("DATA-1".to_owned()),
            due_date: Some(day(2026, 12, 20)),
            ..titled("Export")
        };
        service.create(new, day(2026, 12, 9)).await.unwrap();

        let edit = TaskEdit {
            start_date: Some(day(2026, 12, 1)),
            ..TaskEdit::default()
        };
        let task = service.edit("DATA-1", edit).await.unwrap();
        assert_eq!(task.start_date, day(2026, 12, 1));
        assert_eq!(task.title, "Export");
        assert_eq!(task.reference.as_deref(), Some("DATA-1"));
        assert_eq!(task.due_date, Some(day(2026, 12, 20)));

        let edit = TaskEdit {
            title: Some(" Customer export ".to_owned()),
            reference: Some(None),
            due_date: Some(None),
            ..TaskEdit::default()
        };
        let task = service.edit("1", edit).await.unwrap();
        assert_eq!(task.title, "Customer export");
        assert_eq!(task.reference, None);
        assert_eq!(task.due_date, None);
    }

    #[tokio::test]
    async fn edit_keeps_the_rules_of_a_new_task() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 9);
        let first = NewTask {
            reference: Some("DATA-1".to_owned()),
            due_date: Some(day(2026, 12, 20)),
            ..titled("first")
        };
        service.create(first, today).await.unwrap();
        service.create(titled("second"), today).await.unwrap();

        let late_start = TaskEdit {
            start_date: Some(day(2026, 12, 21)),
            ..TaskEdit::default()
        };
        let blank_title = TaskEdit {
            title: Some("  ".to_owned()),
            ..TaskEdit::default()
        };
        let taken_ref = TaskEdit {
            reference: Some(Some("DATA-1".to_owned())),
            ..TaskEdit::default()
        };
        let both_dates = TaskEdit {
            start_date: Some(day(2026, 12, 21)),
            due_date: Some(Some(day(2026, 12, 30))),
            ..TaskEdit::default()
        };

        assert!(matches!(
            service.edit("1", late_start).await,
            Err(Error::DueBeforeStart)
        ));
        assert!(matches!(
            service.edit("1", blank_title).await,
            Err(Error::EmptyTitle)
        ));
        assert!(matches!(
            service.edit("2", taken_ref).await,
            Err(Error::DuplicateRef(_))
        ));
        assert!(service.edit("1", both_dates).await.is_ok());
    }

    fn titled(title: &str) -> NewTask {
        NewTask {
            title: title.to_owned(),
            ..NewTask::default()
        }
    }

    #[tokio::test]
    async fn create_starts_today_unless_told_otherwise() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);

        let default = service.create(titled("default"), today).await.unwrap();
        let planned = service
            .create(
                NewTask {
                    start_date: Some(day(2026, 12, 15)),
                    ..titled("planned")
                },
                today,
            )
            .await
            .unwrap();

        assert_eq!(default.start_date, today);
        assert_eq!(planned.start_date, day(2026, 12, 15));
    }

    #[tokio::test]
    async fn create_trims_text_and_drops_blank_optionals() {
        let service = TaskService::new(crate::db::test_pool().await);

        let task = service
            .create(
                NewTask {
                    title: "  Billing  ".to_owned(),
                    reference: Some(" DATA-140 ".to_owned()),
                    link: Some("   ".to_owned()),
                    ..NewTask::default()
                },
                day(2026, 12, 8),
            )
            .await
            .unwrap();

        assert_eq!(task.title, "Billing");
        assert_eq!(task.reference.as_deref(), Some("DATA-140"));
        assert_eq!(task.link, None);
    }

    #[tokio::test]
    async fn create_rejects_a_blank_title() {
        let service = TaskService::new(crate::db::test_pool().await);

        let result = service.create(titled("   "), day(2026, 12, 8)).await;

        assert!(matches!(result, Err(Error::EmptyTitle)));
        assert!(service.list(false).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_rejects_a_due_date_before_the_start() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        let due = |date| NewTask {
            due_date: Some(date),
            ..titled("task")
        };

        let before = service.create(due(day(2026, 12, 7)), today).await;
        let same_day = service.create(due(today), today).await;

        assert!(matches!(before, Err(Error::DueBeforeStart)));
        assert!(same_day.is_ok());
    }

    #[tokio::test]
    async fn create_reports_a_duplicate_ref() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        let with_ref = || NewTask {
            reference: Some("DATA-123".to_owned()),
            ..titled("task")
        };

        service.create(with_ref(), today).await.unwrap();
        let result = service.create(with_ref(), today).await;

        assert!(matches!(result, Err(Error::DuplicateRef(reference)) if reference == "DATA-123"));
    }

    #[tokio::test]
    async fn set_status_changes_the_task_named_by_ref_or_id() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        let with_ref = NewTask {
            reference: Some("DATA-123".to_owned()),
            ..titled("with ref")
        };
        service.create(with_ref, today).await.unwrap();
        service.create(titled("without ref"), today).await.unwrap();

        let by_ref = service.set_status("DATA-123", Status::Done).await.unwrap();
        let by_id = service.set_status("2", Status::Archived).await.unwrap();
        let unknown = service.set_status("NOPE-1", Status::Done).await;

        assert_eq!(by_ref.status, Status::Done);
        assert_eq!(by_id.status, Status::Archived);
        assert!(matches!(unknown, Err(Error::TaskNotFound(_))));
    }

    #[tokio::test]
    async fn list_hides_archived_tasks_unless_asked() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        service.create(titled("kept"), today).await.unwrap();
        service.create(titled("old"), today).await.unwrap();
        service.set_status("2", Status::Archived).await.unwrap();

        assert_eq!(service.list(false).await.unwrap().len(), 1);
        assert_eq!(service.list(true).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn set_due_date_moves_clears_and_validates() {
        let service = TaskService::new(crate::db::test_pool().await);
        service
            .create(titled("task"), day(2026, 12, 8))
            .await
            .unwrap();

        let moved = service
            .set_due_date("1", Some(day(2026, 12, 20)))
            .await
            .unwrap();
        let too_early = service.set_due_date("1", Some(day(2026, 12, 1))).await;
        let after_rejection = service.list(false).await.unwrap().remove(0);
        let cleared = service.set_due_date("1", None).await.unwrap();

        assert_eq!(moved.due_date, Some(day(2026, 12, 20)));
        assert!(matches!(too_early, Err(Error::DueBeforeStart)));
        assert_eq!(after_rejection.due_date, Some(day(2026, 12, 20)));
        assert_eq!(cleared.due_date, None);
    }

    #[tokio::test]
    async fn delete_removes_the_task() {
        let service = TaskService::new(crate::db::test_pool().await);
        service
            .create(titled("mistake"), day(2026, 12, 8))
            .await
            .unwrap();

        service.delete("1").await.unwrap();
        let again = service.delete("1").await;

        assert!(service.list(true).await.unwrap().is_empty());
        assert!(matches!(again, Err(Error::TaskNotFound(_))));
    }

    // Also checks that the positions count from 1 without gaps.
    async fn titles(service: &TaskService) -> Vec<String> {
        let tasks = service.list(true).await.unwrap();
        let positions: Vec<i64> = tasks.iter().map(|task| task.position).collect();
        let expected: Vec<i64> = (1..=tasks.len() as i64).collect();
        assert_eq!(positions, expected);
        tasks.into_iter().map(|task| task.title).collect()
    }

    #[tokio::test]
    async fn move_to_reorders_and_a_new_task_goes_last() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        for title in ["one", "two", "three"] {
            service.create(titled(title), today).await.unwrap();
        }

        service.move_to("3", 1).await.unwrap();
        assert_eq!(titles(&service).await, ["three", "one", "two"]);

        let moved = service.move_to("3", 2).await.unwrap();
        assert_eq!(moved.position, 2);
        assert_eq!(titles(&service).await, ["one", "three", "two"]);

        service.move_to("1", 99).await.unwrap();
        assert_eq!(titles(&service).await, ["three", "two", "one"]);

        service.create(titled("four"), today).await.unwrap();
        assert_eq!(titles(&service).await, ["three", "two", "one", "four"]);

        let unknown = service.move_to("NOPE-1", 1).await;
        assert!(matches!(unknown, Err(Error::TaskNotFound(_))));
    }

    #[tokio::test]
    async fn the_order_holds_through_other_changes_and_closes_up_after_a_delete() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);
        for title in ["one", "two", "three"] {
            service.create(titled(title), today).await.unwrap();
        }
        service.move_to("3", 1).await.unwrap();

        service.set_status("3", Status::Archived).await.unwrap();
        service.set_due_date("1", Some(today)).await.unwrap();
        assert_eq!(titles(&service).await, ["three", "one", "two"]);
        let open = service.list(false).await.unwrap();
        assert_eq!(open[0].position, 2);

        service.delete("1").await.unwrap();
        assert_eq!(titles(&service).await, ["three", "two"]);
    }

    #[tokio::test]
    async fn tasks_from_before_they_had_an_order_keep_the_order_of_their_ids() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut before = sqlx::migrate!();
        let migrations = before.migrations.to_vec();
        let earlier = migrations
            .into_iter()
            .filter(|migration| migration.version < 22);
        before.migrations = std::borrow::Cow::Owned(earlier.collect());
        before.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO tasks (id, title, start_date) VALUES \
             (7, 'seven', '2026-12-08'), (2, 'two', '2026-12-08'), (4, 'four', '2026-12-08')",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::migrate!().run(&pool).await.unwrap();

        assert_eq!(
            titles(&TaskService::new(pool)).await,
            ["two", "four", "seven"]
        );
    }

    #[tokio::test]
    async fn list_returns_tasks_in_creation_order() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);

        service.create(titled("first"), today).await.unwrap();
        service.create(titled("second"), today).await.unwrap();

        let tasks = service.list(false).await.unwrap();

        let titles: Vec<&str> = tasks.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }
}
