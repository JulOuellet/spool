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

        let mut conn = self.pool.acquire().await?;
        insert(&mut conn, reference, title, link, start_date, new.due_date)
            .await
            .map_err(|err| match (&err, reference) {
                (sqlx::Error::Database(db), Some(reference)) if db.is_unique_violation() => {
                    Error::DuplicateRef(reference.to_owned())
                }
                _ => err.into(),
            })
    }

    pub async fn list(&self) -> Result<Vec<Task>> {
        let mut conn = self.pool.acquire().await?;
        Ok(list_by_id(&mut conn).await?)
    }
}

fn non_blank(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

async fn list_by_id(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Task>> {
    sqlx::query_as("SELECT * FROM tasks ORDER BY id")
        .fetch_all(conn)
        .await
}

// A task is named by its ref, or by its id when no ref matches.
pub(crate) async fn find_id(
    conn: &mut SqliteConnection,
    selector: &str,
) -> sqlx::Result<Option<TaskId>> {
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
        "INSERT INTO tasks (ref, title, link, start_date, due_date) VALUES (?, ?, ?, ?, ?) RETURNING *",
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
        assert!(service.list().await.unwrap().is_empty());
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
    async fn list_returns_tasks_in_creation_order() {
        let service = TaskService::new(crate::db::test_pool().await);
        let today = day(2026, 12, 8);

        service.create(titled("first"), today).await.unwrap();
        service.create(titled("second"), today).await.unwrap();

        let tasks = service.list().await.unwrap();

        let titles: Vec<&str> = tasks.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }
}
