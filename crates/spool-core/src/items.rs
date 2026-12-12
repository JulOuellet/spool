use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::tasks::{self, TaskId};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ItemId(pub i64);

// Must match the CHECK constraint on items.status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Status {
    Todo,
    InProgress,
    Blocked,
    Done,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Item {
    pub id: ItemId,
    pub task_id: Option<TaskId>,
    pub title: String,
    pub status: Status,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    // Position in the queue, from 1; `None` when the item is not queued.
    pub queue_pos: Option<i64>,
    // Why the item is in the queue.
    pub queue_note: Option<String>,
    // Not a column: filled from item_dependencies.
    #[sqlx(skip)]
    pub depends_on: Vec<ItemId>,
}

#[derive(Debug, Clone, Default)]
pub struct NewItem {
    pub title: String,
    // The ref or id of the task the item belongs to.
    pub task: Option<String>,
    // `None` queues the item only when it has no task.
    pub queue: Option<bool>,
}

// Where a newly queued item goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    End,
    // A position counted from 1; past the end means the end.
    At(usize),
}

#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
}

impl ItemService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, new: NewItem) -> Result<Item> {
        let title = new.title.trim();
        if title.is_empty() {
            return Err(Error::EmptyTitle);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task_id = match &new.task {
            Some(selector) => Some(tasks::require_id(&mut tx, selector).await?),
            None => None,
        };
        let id = insert(&mut tx, title, task_id).await?;
        if new.queue.unwrap_or(task_id.is_none()) {
            place_in_queue(&mut tx, id, None, Place::End).await?;
        }
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn get(&self, id: ItemId) -> Result<Item> {
        let mut conn = self.pool.acquire().await?;
        require(&mut conn, id).await
    }

    pub async fn list(&self) -> Result<Vec<Item>> {
        let mut conn = self.pool.acquire().await?;
        let mut items = select_all(&mut conn).await?;
        attach_dependencies(&mut conn, &mut items).await?;
        Ok(items)
    }

    // The queued items, first to last.
    pub async fn queue(&self) -> Result<Vec<Item>> {
        let mut items = self.list().await?;
        items.retain(|item| item.queue_pos.is_some());
        items.sort_by_key(|item| item.queue_pos);
        Ok(items)
    }

    pub async fn rename(&self, id: ItemId, title: &str) -> Result<Item> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::EmptyTitle);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        update_title(&mut tx, id, title).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    // A done item leaves the queue.
    pub async fn set_status(&self, id: ItemId, status: Status) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        update_status(&mut tx, id, status).await?;
        if status == Status::Done {
            take_out_of_queue(&mut tx, id).await?;
        }
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn remove(&self, id: ItemId) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        delete(&mut tx, id).await?;
        let ids = queued_ids(&mut tx).await?;
        renumber_queue(&mut tx, ids).await?;
        tx.commit().await?;
        Ok(())
    }

    // Queues the item with a note saying why. An item already queued keeps its position
    // and only gets the new note.
    pub async fn enqueue(&self, id: ItemId, note: Option<&str>, place: Place) -> Result<Item> {
        let note = note.map(str::trim).filter(|note| !note.is_empty());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let item = require(&mut tx, id).await?;
        if item.queue_pos.is_some() {
            update_queue_note(&mut tx, id, note).await?;
        } else {
            place_in_queue(&mut tx, id, note, place).await?;
        }
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    // Marks the queue entry as handled. The item itself is unchanged.
    pub async fn unqueue(&self, id: ItemId) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        take_out_of_queue(&mut tx, id).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    // Moves a queued item to `position`, counted from 1.
    pub async fn move_in_queue(&self, id: ItemId, position: usize) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        let mut ids = queued_ids(&mut tx).await?;
        let Some(current) = ids.iter().position(|queued| *queued == id) else {
            return Err(Error::NotQueued(id.0));
        };
        ids.remove(current);
        ids.insert(index_for(position, ids.len()), id);
        renumber_queue(&mut tx, ids).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    // Records that `id` cannot be finished before `depends_on`. Both must belong to the same task.
    pub async fn add_dependency(&self, id: ItemId, depends_on: ItemId) -> Result<Item> {
        if id == depends_on {
            return Err(Error::SelfDependency);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let item = require(&mut tx, id).await?;
        let other = require(&mut tx, depends_on).await?;
        if item.task_id.is_none() || item.task_id != other.task_id {
            return Err(Error::DependencyAcrossTasks);
        }
        if depends_transitively(&mut tx, depends_on, id).await? {
            return Err(Error::DependencyCycle);
        }
        insert_dependency(&mut tx, id, depends_on).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn remove_dependency(&self, id: ItemId, depends_on: ItemId) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        delete_dependency(&mut tx, id, depends_on).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }
}

// Turns a position counted from 1 into an index in a queue of `len` items.
fn index_for(position: usize, len: usize) -> usize {
    position.saturating_sub(1).min(len)
}

// The item with its queue entry and dependencies.
async fn require(conn: &mut SqliteConnection, id: ItemId) -> Result<Item> {
    let item: Option<Item> = sqlx::query_as(
        "SELECT items.*, q.position AS queue_pos, q.note AS queue_note
         FROM items LEFT JOIN queue_entries q ON q.item_id = items.id
         WHERE items.id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;

    let mut item = item.ok_or(Error::ItemNotFound(id.0))?;
    attach_dependencies(conn, std::slice::from_mut(&mut item)).await?;
    Ok(item)
}

async fn select_all(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Item>> {
    sqlx::query_as(
        "SELECT items.*, q.position AS queue_pos, q.note AS queue_note
         FROM items LEFT JOIN queue_entries q ON q.item_id = items.id
         ORDER BY items.id",
    )
    .fetch_all(conn)
    .await
}

async fn insert(
    conn: &mut SqliteConnection,
    title: &str,
    task_id: Option<TaskId>,
) -> sqlx::Result<ItemId> {
    sqlx::query_scalar("INSERT INTO items (title, task_id) VALUES (?, ?) RETURNING id")
        .bind(title)
        .bind(task_id)
        .fetch_one(conn)
        .await
}

async fn update_title(conn: &mut SqliteConnection, id: ItemId, title: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE items SET title = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ?",
    )
    .bind(title)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn update_status(
    conn: &mut SqliteConnection,
    id: ItemId,
    status: Status,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE items SET status = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ?",
    )
    .bind(status)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn delete(conn: &mut SqliteConnection, id: ItemId) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM items WHERE id = ?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

async fn queued_ids(conn: &mut SqliteConnection) -> sqlx::Result<Vec<ItemId>> {
    sqlx::query_scalar("SELECT item_id FROM queue_entries ORDER BY position, item_id")
        .fetch_all(conn)
        .await
}

// Rewrites positions as 1, 2, 3... in the given order.
async fn renumber_queue(conn: &mut SqliteConnection, ids: Vec<ItemId>) -> sqlx::Result<()> {
    for (index, id) in ids.into_iter().enumerate() {
        sqlx::query("UPDATE queue_entries SET position = ? WHERE item_id = ?")
            .bind(index as i64 + 1)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn place_in_queue(
    conn: &mut SqliteConnection,
    id: ItemId,
    note: Option<&str>,
    place: Place,
) -> sqlx::Result<()> {
    let mut ids = queued_ids(conn).await?;
    let index = match place {
        Place::End => ids.len(),
        Place::At(position) => index_for(position, ids.len()),
    };
    ids.insert(index, id);

    sqlx::query("INSERT INTO queue_entries (item_id, position, note) VALUES (?, 0, ?)")
        .bind(id)
        .bind(note)
        .execute(&mut *conn)
        .await?;
    renumber_queue(conn, ids).await
}

async fn take_out_of_queue(conn: &mut SqliteConnection, id: ItemId) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM queue_entries WHERE item_id = ?")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let ids = queued_ids(conn).await?;
    renumber_queue(conn, ids).await
}

async fn update_queue_note(
    conn: &mut SqliteConnection,
    id: ItemId,
    note: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE queue_entries SET note = ? WHERE item_id = ?")
        .bind(note)
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

async fn attach_dependencies(conn: &mut SqliteConnection, items: &mut [Item]) -> sqlx::Result<()> {
    let pairs: Vec<(ItemId, ItemId)> = sqlx::query_as(
        "SELECT item_id, depends_on_id FROM item_dependencies ORDER BY item_id, depends_on_id",
    )
    .fetch_all(conn)
    .await?;

    for item in items {
        item.depends_on = pairs
            .iter()
            .filter(|(item_id, _)| *item_id == item.id)
            .map(|(_, depends_on)| *depends_on)
            .collect();
    }
    Ok(())
}

async fn insert_dependency(
    conn: &mut SqliteConnection,
    id: ItemId,
    depends_on: ItemId,
) -> sqlx::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO item_dependencies (item_id, depends_on_id) VALUES (?, ?)")
        .bind(id)
        .bind(depends_on)
        .execute(conn)
        .await?;
    Ok(())
}

async fn delete_dependency(
    conn: &mut SqliteConnection,
    id: ItemId,
    depends_on: ItemId,
) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM item_dependencies WHERE item_id = ? AND depends_on_id = ?")
        .bind(id)
        .bind(depends_on)
        .execute(conn)
        .await?;
    Ok(())
}

// Whether `from` depends on `target`, directly or through other items.
async fn depends_transitively(
    conn: &mut SqliteConnection,
    from: ItemId,
    target: ItemId,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "WITH RECURSIVE reachable (id) AS (
             SELECT depends_on_id FROM item_dependencies WHERE item_id = ?1
             UNION
             SELECT d.depends_on_id FROM item_dependencies d JOIN reachable r ON d.item_id = r.id
         )
         SELECT EXISTS (SELECT 1 FROM reachable WHERE id = ?2)",
    )
    .bind(from)
    .bind(target)
    .fetch_one(conn)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_off(title: &str) -> NewItem {
        NewItem {
            title: title.to_owned(),
            ..NewItem::default()
        }
    }

    #[tokio::test]
    async fn rename_changes_the_title_and_refuses_a_blank_one() {
        let service = ItemService::new(crate::db::test_pool().await);
        let item = service.create(one_off("reveiw PR")).await.unwrap();

        let renamed = service.rename(item.id, " review PR ").await.unwrap();

        assert_eq!(renamed.title, "review PR");
        assert_eq!(renamed.queue_pos, Some(1));
        assert!(matches!(
            service.rename(item.id, "  ").await,
            Err(Error::EmptyTitle)
        ));
    }

    fn in_task(title: &str, task: &str) -> NewItem {
        NewItem {
            task: Some(task.to_owned()),
            ..one_off(title)
        }
    }

    async fn task_with_ref(pool: &SqlitePool, reference: &str) -> TaskId {
        let new = tasks::NewTask {
            title: "task".to_owned(),
            reference: Some(reference.to_owned()),
            ..Default::default()
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let service = tasks::TaskService::new(pool.clone());
        service.create(new, today).await.unwrap().id
    }

    // A task with three items (ids 1 to 3), none of them queued.
    async fn service_with_chain() -> ItemService {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);
        for title in ["design", "build", "ship"] {
            service.create(in_task(title, "DATA-123")).await.unwrap();
        }
        service
    }

    async fn queue_titles(service: &ItemService) -> Vec<String> {
        let queue = service.queue().await.unwrap();
        let positions: Vec<i64> = queue.iter().filter_map(|item| item.queue_pos).collect();
        let expected: Vec<i64> = (1..=queue.len() as i64).collect();
        assert_eq!(
            positions, expected,
            "positions must count from 1 without gaps"
        );
        queue.into_iter().map(|item| item.title).collect()
    }

    #[tokio::test]
    async fn create_returns_the_stored_item() {
        let service = ItemService::new(crate::db::test_pool().await);

        let item = service.create(one_off("  review PR  ")).await.unwrap();

        assert_eq!(item.id, ItemId(1));
        assert_eq!(item.task_id, None);
        assert_eq!(item.title, "review PR");
        assert_eq!(item.status, Status::Todo);
        assert!(item.depends_on.is_empty());
    }

    #[tokio::test]
    async fn create_rejects_a_blank_title() {
        let service = ItemService::new(crate::db::test_pool().await);

        let result = service.create(one_off("   ")).await;

        assert!(matches!(result, Err(Error::EmptyTitle)));
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_queues_one_offs_but_not_task_items_unless_told() {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);

        let one_off_item = service.create(one_off("reply to Sam")).await.unwrap();
        let task_item = service.create(in_task("build", "DATA-123")).await.unwrap();
        let queued_task_item = service
            .create(NewItem {
                queue: Some(true),
                ..in_task("decide", "DATA-123")
            })
            .await
            .unwrap();
        let unqueued_one_off = service
            .create(NewItem {
                queue: Some(false),
                ..one_off("someday")
            })
            .await
            .unwrap();

        assert_eq!(one_off_item.queue_pos, Some(1));
        assert_eq!(task_item.queue_pos, None);
        assert_eq!(queued_task_item.queue_pos, Some(2));
        assert_eq!(unqueued_one_off.queue_pos, None);
        assert_eq!(service.list().await.unwrap().len(), 4);
        assert_eq!(queue_titles(&service).await, ["reply to Sam", "decide"]);
    }

    #[tokio::test]
    async fn create_links_the_item_to_a_task_named_by_ref_or_id() {
        let pool = crate::db::test_pool().await;
        let task_id = task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);

        let by_ref = service.create(in_task("by ref", "DATA-123")).await.unwrap();
        let by_id = service.create(in_task("by id", "1")).await.unwrap();
        let no_task = service.create(one_off("one-off")).await.unwrap();

        assert_eq!(by_ref.task_id, Some(task_id));
        assert_eq!(by_id.task_id, Some(task_id));
        assert_eq!(no_task.task_id, None);
    }

    #[tokio::test]
    async fn create_prefers_a_ref_over_an_id() {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "first").await;
        let named_one = task_with_ref(&pool, "1").await;
        let service = ItemService::new(pool);

        let item = service.create(in_task("item", "1")).await.unwrap();

        assert_eq!(item.task_id, Some(named_one));
    }

    #[tokio::test]
    async fn create_rejects_an_unknown_task() {
        let service = ItemService::new(crate::db::test_pool().await);

        let result = service.create(in_task("item", "NOPE-1")).await;

        assert!(matches!(result, Err(Error::TaskNotFound(task)) if task == "NOPE-1"));
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_a_task_deletes_its_items_only() {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool.clone());
        service
            .create(in_task("in task", "DATA-123"))
            .await
            .unwrap();
        service.create(one_off("one-off")).await.unwrap();

        sqlx::query("DELETE FROM tasks")
            .execute(&pool)
            .await
            .unwrap();

        let titles: Vec<String> = service
            .list()
            .await
            .unwrap()
            .into_iter()
            .map(|item| item.title)
            .collect();
        assert_eq!(titles, ["one-off"]);
    }

    #[tokio::test]
    async fn set_status_allows_several_items_in_progress() {
        let service = service_with_chain().await;

        let first = service
            .set_status(ItemId(1), Status::InProgress)
            .await
            .unwrap();
        let second = service
            .set_status(ItemId(2), Status::InProgress)
            .await
            .unwrap();
        let unknown = service.set_status(ItemId(99), Status::Done).await;

        assert_eq!(first.status, Status::InProgress);
        assert_eq!(second.status, Status::InProgress);
        assert!(matches!(unknown, Err(Error::ItemNotFound(99))));
    }

    #[tokio::test]
    async fn starting_an_item_keeps_it_queued_but_finishing_it_does_not() {
        let service = ItemService::new(crate::db::test_pool().await);
        service.create(one_off("first")).await.unwrap();
        service.create(one_off("second")).await.unwrap();

        let started = service
            .set_status(ItemId(1), Status::InProgress)
            .await
            .unwrap();
        assert_eq!(started.queue_pos, Some(1));

        let done = service.set_status(ItemId(1), Status::Done).await.unwrap();

        assert_eq!(done.queue_pos, None);
        assert_eq!(queue_titles(&service).await, ["second"]);
    }

    #[tokio::test]
    async fn remove_deletes_the_item_and_closes_the_gap_in_the_queue() {
        let service = ItemService::new(crate::db::test_pool().await);
        for title in ["first", "second", "third"] {
            service.create(one_off(title)).await.unwrap();
        }

        service.remove(ItemId(2)).await.unwrap();
        let again = service.remove(ItemId(2)).await;

        assert_eq!(queue_titles(&service).await, ["first", "third"]);
        assert!(matches!(again, Err(Error::ItemNotFound(_))));
    }

    #[tokio::test]
    async fn enqueue_puts_an_item_at_the_end_or_at_a_position_with_a_note() {
        let service = service_with_chain().await;

        let design = service.enqueue(ItemId(1), None, Place::End).await.unwrap();
        service
            .enqueue(ItemId(2), Some("  v1 or v2 schema?  "), Place::End)
            .await
            .unwrap();
        let ship = service
            .enqueue(ItemId(3), Some("  "), Place::At(1))
            .await
            .unwrap();

        assert_eq!(design.queue_pos, Some(1));
        assert_eq!(ship.queue_pos, Some(1));
        assert_eq!(ship.queue_note, None);
        assert_eq!(queue_titles(&service).await, ["ship", "design", "build"]);
        assert_eq!(
            service.queue().await.unwrap()[2].queue_note.as_deref(),
            Some("v1 or v2 schema?")
        );
    }

    #[tokio::test]
    async fn enqueue_again_changes_the_note_and_keeps_the_position() {
        let service = service_with_chain().await;
        service.enqueue(ItemId(1), None, Place::End).await.unwrap();
        service.enqueue(ItemId(2), None, Place::End).await.unwrap();

        let again = service
            .enqueue(ItemId(2), Some("needs a decision"), Place::At(1))
            .await
            .unwrap();

        assert_eq!(again.queue_pos, Some(2));
        assert_eq!(again.queue_note.as_deref(), Some("needs a decision"));
        assert_eq!(queue_titles(&service).await, ["design", "build"]);
    }

    #[tokio::test]
    async fn unqueue_takes_the_item_out_and_leaves_it_otherwise_unchanged() {
        let service = service_with_chain().await;
        service
            .enqueue(ItemId(1), Some("question"), Place::End)
            .await
            .unwrap();
        service.enqueue(ItemId(2), None, Place::End).await.unwrap();
        service
            .set_status(ItemId(1), Status::InProgress)
            .await
            .unwrap();

        let handled = service.unqueue(ItemId(1)).await.unwrap();
        let not_queued = service.unqueue(ItemId(3)).await.unwrap();

        assert_eq!(handled.queue_pos, None);
        assert_eq!(handled.queue_note, None);
        assert_eq!(handled.status, Status::InProgress);
        assert_eq!(not_queued.queue_pos, None);
        assert_eq!(queue_titles(&service).await, ["build"]);
    }

    #[tokio::test]
    async fn move_in_queue_reorders() {
        let service = service_with_chain().await;
        for id in 1..=3 {
            service.enqueue(ItemId(id), None, Place::End).await.unwrap();
        }

        service.move_in_queue(ItemId(3), 1).await.unwrap();
        assert_eq!(queue_titles(&service).await, ["ship", "design", "build"]);

        service.move_in_queue(ItemId(3), 2).await.unwrap();
        assert_eq!(queue_titles(&service).await, ["design", "ship", "build"]);

        service.move_in_queue(ItemId(1), 99).await.unwrap();
        assert_eq!(queue_titles(&service).await, ["ship", "build", "design"]);
    }

    #[tokio::test]
    async fn move_in_queue_rejects_an_item_that_is_not_queued() {
        let service = service_with_chain().await;

        let result = service.move_in_queue(ItemId(1), 1).await;

        assert!(matches!(result, Err(Error::NotQueued(1))));
    }

    #[tokio::test]
    async fn add_dependency_is_listed_on_the_item_and_can_be_removed() {
        let service = service_with_chain().await;

        service.add_dependency(ItemId(3), ItemId(1)).await.unwrap();
        service.add_dependency(ItemId(3), ItemId(2)).await.unwrap();
        let twice = service.add_dependency(ItemId(3), ItemId(2)).await.unwrap();

        assert_eq!(twice.depends_on, [ItemId(1), ItemId(2)]);
        assert_eq!(
            service.list().await.unwrap()[2].depends_on,
            [ItemId(1), ItemId(2)]
        );
        assert_eq!(
            service
                .set_status(ItemId(3), Status::InProgress)
                .await
                .unwrap()
                .depends_on,
            [ItemId(1), ItemId(2)]
        );

        let removed = service
            .remove_dependency(ItemId(3), ItemId(1))
            .await
            .unwrap();

        assert_eq!(removed.depends_on, [ItemId(2)]);
    }

    #[tokio::test]
    async fn add_dependency_rejects_loops() {
        let service = service_with_chain().await;
        service.add_dependency(ItemId(2), ItemId(1)).await.unwrap();
        service.add_dependency(ItemId(3), ItemId(2)).await.unwrap();

        let on_itself = service.add_dependency(ItemId(1), ItemId(1)).await;
        let direct = service.add_dependency(ItemId(1), ItemId(2)).await;
        let through_another = service.add_dependency(ItemId(1), ItemId(3)).await;

        assert!(matches!(on_itself, Err(Error::SelfDependency)));
        assert!(matches!(direct, Err(Error::DependencyCycle)));
        assert!(matches!(through_another, Err(Error::DependencyCycle)));
    }

    #[tokio::test]
    async fn add_dependency_stays_within_one_task() {
        let service = service_with_chain().await;
        task_with_ref(&service.pool, "PLAT-77").await;
        let other_task = service.create(in_task("other", "PLAT-77")).await.unwrap();
        let first_one_off = service.create(one_off("one-off")).await.unwrap();
        let second_one_off = service.create(one_off("another")).await.unwrap();

        let across = service.add_dependency(ItemId(1), other_task.id).await;
        let with_one_off = service.add_dependency(ItemId(1), first_one_off.id).await;
        let between_one_offs = service
            .add_dependency(first_one_off.id, second_one_off.id)
            .await;
        let unknown = service.add_dependency(ItemId(1), ItemId(99)).await;

        assert!(matches!(across, Err(Error::DependencyAcrossTasks)));
        assert!(matches!(with_one_off, Err(Error::DependencyAcrossTasks)));
        assert!(matches!(
            between_one_offs,
            Err(Error::DependencyAcrossTasks)
        ));
        assert!(matches!(unknown, Err(Error::ItemNotFound(99))));
    }

    #[tokio::test]
    async fn removing_an_item_removes_its_dependencies() {
        let service = service_with_chain().await;
        service.add_dependency(ItemId(2), ItemId(1)).await.unwrap();

        service.remove(ItemId(1)).await.unwrap();

        assert!(service.list().await.unwrap()[0].depends_on.is_empty());
    }
}
