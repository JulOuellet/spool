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
    pub queue_pos: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    // Not a column: filled from item_dependencies by the service.
    #[sqlx(skip)]
    pub depends_on: Vec<ItemId>,
}

#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
}

impl ItemService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // `task` names the task the item belongs to, by ref or by id.
    pub async fn create(&self, title: &str, task: Option<&str>) -> Result<Item> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::EmptyTitle);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task_id = match task {
            Some(selector) => Some(tasks::require_id(&mut tx, selector).await?),
            None => None,
        };
        let queue_pos = next_queue_pos(&mut tx).await?;
        let item = insert(&mut tx, title, task_id, queue_pos).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn queue(&self) -> Result<Vec<Item>> {
        let mut conn = self.pool.acquire().await?;
        let mut items = list_by_queue_pos(&mut conn).await?;
        attach_dependencies(&mut conn, &mut items).await?;
        Ok(items)
    }

    pub async fn set_status(&self, id: ItemId, status: Status) -> Result<Item> {
        let mut conn = self.pool.acquire().await?;
        let item = update_status(&mut conn, id, status)
            .await?
            .ok_or(Error::ItemNotFound(id.0))?;
        Ok(with_dependencies(&mut conn, item).await?)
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
        let item = with_dependencies(&mut tx, item).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn remove_dependency(&self, id: ItemId, depends_on: ItemId) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let item = require(&mut tx, id).await?;
        delete_dependency(&mut tx, id, depends_on).await?;
        let item = with_dependencies(&mut tx, item).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn remove(&self, id: ItemId) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        if delete(&mut conn, id).await? {
            Ok(())
        } else {
            Err(Error::ItemNotFound(id.0))
        }
    }
}

async fn require(conn: &mut SqliteConnection, id: ItemId) -> Result<Item> {
    sqlx::query_as("SELECT * FROM items WHERE id = ?")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(Error::ItemNotFound(id.0))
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

async fn with_dependencies(conn: &mut SqliteConnection, mut item: Item) -> sqlx::Result<Item> {
    attach_dependencies(conn, std::slice::from_mut(&mut item)).await?;
    Ok(item)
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

async fn update_status(
    conn: &mut SqliteConnection,
    id: ItemId,
    status: Status,
) -> sqlx::Result<Option<Item>> {
    sqlx::query_as(
        "UPDATE items SET status = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
         WHERE id = ? RETURNING *",
    )
    .bind(status)
    .bind(id)
    .fetch_optional(conn)
    .await
}

// Returns whether an item was deleted.
async fn delete(conn: &mut SqliteConnection, id: ItemId) -> sqlx::Result<bool> {
    let result = sqlx::query("DELETE FROM items WHERE id = ?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

async fn insert(
    conn: &mut SqliteConnection,
    title: &str,
    task_id: Option<TaskId>,
    queue_pos: i64,
) -> sqlx::Result<Item> {
    sqlx::query_as("INSERT INTO items (title, task_id, queue_pos) VALUES (?, ?, ?) RETURNING *")
        .bind(title)
        .bind(task_id)
        .bind(queue_pos)
        .fetch_one(conn)
        .await
}

async fn next_queue_pos(conn: &mut SqliteConnection) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COALESCE(MAX(queue_pos), 0) + 1 FROM items")
        .fetch_one(conn)
        .await
}

async fn list_by_queue_pos(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Item>> {
    sqlx::query_as("SELECT * FROM items ORDER BY queue_pos, id")
        .fetch_all(conn)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn insert_returns_the_stored_item() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();

        let item = insert(&mut conn, "review PR", None, 1).await.unwrap();

        assert_eq!(item.id, ItemId(1));
        assert_eq!(item.task_id, None);
        assert_eq!(item.title, "review PR");
        assert_eq!(item.status, Status::Todo);
        assert_eq!(item.queue_pos, 1);
    }

    #[tokio::test]
    async fn list_orders_by_queue_pos_not_insertion() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();

        insert(&mut conn, "second", None, 2).await.unwrap();
        insert(&mut conn, "first", None, 1).await.unwrap();

        let items = list_by_queue_pos(&mut conn).await.unwrap();

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }

    #[tokio::test]
    async fn create_appends_to_the_end_of_the_queue() {
        let service = ItemService::new(crate::db::test_pool().await);

        let first = service.create("first", None).await.unwrap();
        let second = service.create("second", None).await.unwrap();

        assert_eq!(first.queue_pos, 1);
        assert_eq!(second.queue_pos, 2);
        assert_eq!(service.queue().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn create_rejects_a_blank_title() {
        let service = ItemService::new(crate::db::test_pool().await);

        let result = service.create("   ", None).await;

        assert!(matches!(result, Err(Error::EmptyTitle)));
        assert!(service.queue().await.unwrap().is_empty());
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

    #[tokio::test]
    async fn create_links_the_item_to_a_task_named_by_ref_or_id() {
        let pool = crate::db::test_pool().await;
        let task_id = task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);

        let by_ref = service.create("by ref", Some("DATA-123")).await.unwrap();
        let by_id = service.create("by id", Some("1")).await.unwrap();
        let one_off = service.create("one-off", None).await.unwrap();

        assert_eq!(by_ref.task_id, Some(task_id));
        assert_eq!(by_id.task_id, Some(task_id));
        assert_eq!(one_off.task_id, None);
    }

    #[tokio::test]
    async fn create_prefers_a_ref_over_an_id() {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "first").await;
        let named_one = task_with_ref(&pool, "1").await;
        let service = ItemService::new(pool);

        let item = service.create("item", Some("1")).await.unwrap();

        assert_eq!(item.task_id, Some(named_one));
    }

    #[tokio::test]
    async fn create_rejects_an_unknown_task() {
        let service = ItemService::new(crate::db::test_pool().await);

        let result = service.create("item", Some("NOPE-1")).await;

        assert!(matches!(result, Err(Error::TaskNotFound(task)) if task == "NOPE-1"));
        assert!(service.queue().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_a_task_deletes_its_items_only() {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool.clone());
        service.create("in task", Some("DATA-123")).await.unwrap();
        service.create("one-off", None).await.unwrap();

        sqlx::query("DELETE FROM tasks")
            .execute(&pool)
            .await
            .unwrap();

        let titles: Vec<String> = service
            .queue()
            .await
            .unwrap()
            .into_iter()
            .map(|item| item.title)
            .collect();
        assert_eq!(titles, ["one-off"]);
    }

    #[tokio::test]
    async fn set_status_changes_only_the_status() {
        let service = ItemService::new(crate::db::test_pool().await);
        let created = service.create("item", None).await.unwrap();

        let started = service
            .set_status(created.id, Status::InProgress)
            .await
            .unwrap();
        let unknown = service.set_status(ItemId(99), Status::Done).await;

        assert_eq!(started.status, Status::InProgress);
        assert_eq!(started.queue_pos, created.queue_pos);
        assert!(matches!(unknown, Err(Error::ItemNotFound(99))));
    }

    #[tokio::test]
    async fn remove_deletes_the_item_and_keeps_the_others_in_place() {
        let service = ItemService::new(crate::db::test_pool().await);
        let first = service.create("first", None).await.unwrap();
        service.create("second", None).await.unwrap();

        service.remove(first.id).await.unwrap();
        let again = service.remove(first.id).await;
        let third = service.create("third", None).await.unwrap();

        let positions: Vec<i64> = service
            .queue()
            .await
            .unwrap()
            .iter()
            .map(|item| item.queue_pos)
            .collect();
        assert_eq!(positions, [2, 3]);
        assert_eq!(third.queue_pos, 3);
        assert!(matches!(again, Err(Error::ItemNotFound(_))));
    }

    // Three items of one task, with ids 1 to 3.
    async fn service_with_chain() -> ItemService {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);
        for title in ["design", "build", "ship"] {
            service.create(title, Some("DATA-123")).await.unwrap();
        }
        service
    }

    #[tokio::test]
    async fn add_dependency_is_listed_on_the_item_and_can_be_removed() {
        let service = service_with_chain().await;

        service.add_dependency(ItemId(3), ItemId(1)).await.unwrap();
        service.add_dependency(ItemId(3), ItemId(2)).await.unwrap();
        let twice = service.add_dependency(ItemId(3), ItemId(2)).await.unwrap();

        assert_eq!(twice.depends_on, [ItemId(1), ItemId(2)]);
        assert_eq!(
            service.queue().await.unwrap()[2].depends_on,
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
        let other_task = service.create("other", Some("PLAT-77")).await.unwrap();
        let one_off = service.create("one-off", None).await.unwrap();
        let another_one_off = service.create("another", None).await.unwrap();

        let across = service.add_dependency(ItemId(1), other_task.id).await;
        let with_one_off = service.add_dependency(ItemId(1), one_off.id).await;
        let between_one_offs = service.add_dependency(one_off.id, another_one_off.id).await;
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

        assert!(service.queue().await.unwrap()[0].depends_on.is_empty());
    }

    #[tokio::test]
    async fn queue_returns_items_in_order() {
        let pool = crate::db::test_pool().await;
        {
            let mut conn = pool.acquire().await.unwrap();
            insert(&mut conn, "second", None, 2).await.unwrap();
            insert(&mut conn, "first", None, 1).await.unwrap();
        }
        let service = ItemService::new(pool);

        let items = service.queue().await.unwrap();

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }
}
