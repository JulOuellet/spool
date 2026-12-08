use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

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
    pub title: String,
    pub status: Status,
    pub queue_pos: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
}

impl ItemService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, title: &str) -> Result<Item> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::EmptyTitle);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let queue_pos = next_queue_pos(&mut tx).await?;
        let item = insert(&mut tx, title, queue_pos).await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn queue(&self) -> Result<Vec<Item>> {
        let mut conn = self.pool.acquire().await?;
        Ok(list_by_queue_pos(&mut conn).await?)
    }
}

async fn insert(conn: &mut SqliteConnection, title: &str, queue_pos: i64) -> sqlx::Result<Item> {
    sqlx::query_as("INSERT INTO items (title, queue_pos) VALUES (?, ?) RETURNING *")
        .bind(title)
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

        let item = insert(&mut conn, "review PR", 1).await.unwrap();

        assert_eq!(item.id, ItemId(1));
        assert_eq!(item.title, "review PR");
        assert_eq!(item.status, Status::Todo);
        assert_eq!(item.queue_pos, 1);
    }

    #[tokio::test]
    async fn list_orders_by_queue_pos_not_insertion() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();

        insert(&mut conn, "second", 2).await.unwrap();
        insert(&mut conn, "first", 1).await.unwrap();

        let items = list_by_queue_pos(&mut conn).await.unwrap();

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }

    #[tokio::test]
    async fn create_appends_to_the_end_of_the_queue() {
        let service = ItemService::new(crate::db::test_pool().await);

        let first = service.create("first").await.unwrap();
        let second = service.create("second").await.unwrap();

        assert_eq!(first.queue_pos, 1);
        assert_eq!(second.queue_pos, 2);
        assert_eq!(service.queue().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn create_rejects_a_blank_title() {
        let service = ItemService::new(crate::db::test_pool().await);

        let result = service.create("   ").await;

        assert!(matches!(result, Err(Error::EmptyTitle)));
        assert!(service.queue().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn queue_returns_items_in_order() {
        let pool = crate::db::test_pool().await;
        {
            let mut conn = pool.acquire().await.unwrap();
            insert(&mut conn, "second", 2).await.unwrap();
            insert(&mut conn, "first", 1).await.unwrap();
        }
        let service = ItemService::new(pool);

        let items = service.queue().await.unwrap();

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }
}
