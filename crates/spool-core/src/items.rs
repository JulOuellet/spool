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
    // Not a column: filled from item_dependencies.
    #[sqlx(skip)]
    pub depends_on: Vec<ItemId>,
}

#[derive(Debug, Clone, Default)]
pub struct NewItem {
    pub title: String,
    // The ref or id of the task the item belongs to.
    pub task: String,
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
        let task_id = tasks::require_id(&mut tx, &new.task).await?;
        let id = insert(&mut tx, title, task_id).await?;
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

    pub async fn set_status(&self, id: ItemId, status: Status) -> Result<Item> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        update_status(&mut tx, id, status).await?;
        let item = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn remove(&self, id: ItemId) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        require(&mut tx, id).await?;
        delete(&mut tx, id).await?;
        tx.commit().await?;
        Ok(())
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

// The item with its dependencies.
pub(crate) async fn require(conn: &mut SqliteConnection, id: ItemId) -> Result<Item> {
    let item: Option<Item> = sqlx::query_as("SELECT * FROM items WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;

    let mut item = item.ok_or(Error::ItemNotFound(id.0))?;
    attach_dependencies(conn, std::slice::from_mut(&mut item)).await?;
    Ok(item)
}

async fn select_all(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Item>> {
    sqlx::query_as("SELECT * FROM items ORDER BY id")
        .fetch_all(conn)
        .await
}

async fn insert(conn: &mut SqliteConnection, title: &str, task_id: TaskId) -> sqlx::Result<ItemId> {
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

    fn in_task(title: &str, task: &str) -> NewItem {
        NewItem {
            title: title.to_owned(),
            task: task.to_owned(),
        }
    }

    // Items without a task are no longer created, but older databases hold some.
    async fn one_off(pool: &SqlitePool, title: &str) -> ItemId {
        sqlx::query_scalar("INSERT INTO items (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(pool)
            .await
            .unwrap()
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

    async fn service_with_task() -> ItemService {
        let pool = crate::db::test_pool().await;
        task_with_ref(&pool, "DATA-123").await;
        ItemService::new(pool)
    }

    // A task with three items (ids 1 to 3).
    async fn service_with_chain() -> ItemService {
        let service = service_with_task().await;
        for title in ["design", "build", "ship"] {
            service.create(in_task(title, "DATA-123")).await.unwrap();
        }
        service
    }

    #[tokio::test]
    async fn rename_changes_the_title_and_refuses_a_blank_one() {
        let service = service_with_task().await;
        let item = service
            .create(in_task("reveiw PR", "DATA-123"))
            .await
            .unwrap();

        let renamed = service.rename(item.id, " review PR ").await.unwrap();

        assert_eq!(renamed.title, "review PR");
        assert!(matches!(
            service.rename(item.id, "  ").await,
            Err(Error::EmptyTitle)
        ));
    }

    #[tokio::test]
    async fn create_returns_the_stored_item() {
        let service = service_with_task().await;

        let item = service
            .create(in_task("  review PR  ", "DATA-123"))
            .await
            .unwrap();

        assert_eq!(item.id, ItemId(1));
        assert_eq!(item.task_id, Some(TaskId(1)));
        assert_eq!(item.title, "review PR");
        assert_eq!(item.status, Status::Todo);
        assert!(item.depends_on.is_empty());
    }

    #[tokio::test]
    async fn create_rejects_a_blank_title() {
        let service = service_with_task().await;

        let result = service.create(in_task("   ", "DATA-123")).await;

        assert!(matches!(result, Err(Error::EmptyTitle)));
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_links_the_item_to_a_task_named_by_ref_or_id() {
        let pool = crate::db::test_pool().await;
        let task_id = task_with_ref(&pool, "DATA-123").await;
        let service = ItemService::new(pool);

        let by_ref = service.create(in_task("by ref", "DATA-123")).await.unwrap();
        let by_id = service.create(in_task("by id", "1")).await.unwrap();

        assert_eq!(by_ref.task_id, Some(task_id));
        assert_eq!(by_id.task_id, Some(task_id));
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

        let unknown = service.create(in_task("item", "NOPE-1")).await;
        let unnamed = service.create(in_task("item", "")).await;

        assert!(matches!(unknown, Err(Error::TaskNotFound(task)) if task == "NOPE-1"));
        assert!(matches!(unnamed, Err(Error::TaskNotFound(_))));
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_a_task_deletes_its_items_only() {
        let service = service_with_task().await;
        service
            .create(in_task("in task", "DATA-123"))
            .await
            .unwrap();
        one_off(&service.pool, "one-off").await;

        sqlx::query("DELETE FROM tasks")
            .execute(&service.pool)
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
    async fn remove_deletes_the_item() {
        let service = service_with_chain().await;

        service.remove(ItemId(2)).await.unwrap();
        let again = service.remove(ItemId(2)).await;

        assert_eq!(service.list().await.unwrap().len(), 2);
        assert!(matches!(again, Err(Error::ItemNotFound(_))));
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
        let first_one_off = one_off(&service.pool, "one-off").await;
        let second_one_off = one_off(&service.pool, "another").await;

        let across = service.add_dependency(ItemId(1), other_task.id).await;
        let with_one_off = service.add_dependency(ItemId(1), first_one_off).await;
        let between_one_offs = service.add_dependency(first_one_off, second_one_off).await;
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
