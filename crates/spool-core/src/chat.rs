use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct MessageId(pub i64);

// Must match the CHECK constraint on chat_messages.role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Role {
    User,
    Manager,
    /// Something the manager did; the body is the command it ran.
    Tool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Message {
    pub id: MessageId,
    /// The Claude Code conversation the message belongs to.
    pub session_id: String,
    pub role: Role,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct ChatService {
    pool: SqlitePool,
}

impl ChatService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn append(&self, session_id: &str, role: Role, body: &str) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        Ok(insert(&mut conn, session_id, role, body).await?)
    }

    /// The messages of one conversation, oldest first.
    pub async fn history(&self, session_id: &str) -> Result<Vec<Message>> {
        let mut conn = self.pool.acquire().await?;
        Ok(list_by_id(&mut conn, session_id).await?)
    }

    /// The conversation that was last written to, if there has been one.
    pub async fn latest_session(&self) -> Result<Option<String>> {
        let mut conn = self.pool.acquire().await?;
        Ok(find_latest_session(&mut conn).await?)
    }
}

async fn insert(
    conn: &mut SqliteConnection,
    session_id: &str,
    role: Role,
    body: &str,
) -> sqlx::Result<Message> {
    sqlx::query_as(
        "INSERT INTO chat_messages (session_id, role, body) VALUES (?, ?, ?) RETURNING *",
    )
    .bind(session_id)
    .bind(role)
    .bind(body)
    .fetch_one(conn)
    .await
}

async fn list_by_id(conn: &mut SqliteConnection, session_id: &str) -> sqlx::Result<Vec<Message>> {
    sqlx::query_as("SELECT * FROM chat_messages WHERE session_id = ? ORDER BY id")
        .bind(session_id)
        .fetch_all(conn)
        .await
}

async fn find_latest_session(conn: &mut SqliteConnection) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT session_id FROM chat_messages ORDER BY id DESC LIMIT 1")
        .fetch_optional(conn)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn service() -> ChatService {
        ChatService::new(crate::db::test_pool().await)
    }

    #[tokio::test]
    async fn history_returns_one_conversation_oldest_first() {
        let chat = service().await;
        chat.append("a", Role::User, "what is next?").await.unwrap();
        chat.append("b", Role::User, "another conversation")
            .await
            .unwrap();
        chat.append("a", Role::Tool, "spool queue").await.unwrap();
        chat.append("a", Role::Manager, "The extractor.")
            .await
            .unwrap();

        let history = chat.history("a").await.unwrap();

        let roles: Vec<Role> = history.iter().map(|message| message.role).collect();
        assert_eq!(roles, [Role::User, Role::Tool, Role::Manager]);
        assert_eq!(history[2].body, "The extractor.");
    }

    #[tokio::test]
    async fn append_trims_the_body_and_rejects_an_empty_one() {
        let chat = service().await;

        let message = chat.append("a", Role::User, "  hello \n").await.unwrap();
        let empty = chat.append("a", Role::User, "  \n").await;

        assert_eq!(message.body, "hello");
        assert!(matches!(empty, Err(Error::EmptyMessage)));
    }

    #[tokio::test]
    async fn latest_session_is_the_one_last_written_to() {
        let chat = service().await;
        assert_eq!(chat.latest_session().await.unwrap(), None);

        chat.append("a", Role::User, "first").await.unwrap();
        chat.append("b", Role::User, "second").await.unwrap();
        chat.append("a", Role::User, "third").await.unwrap();

        assert_eq!(chat.latest_session().await.unwrap().as_deref(), Some("a"));
    }
}
