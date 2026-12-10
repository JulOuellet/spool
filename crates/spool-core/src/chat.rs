use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::tasks::TaskId;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct MessageId(pub i64);

/// Whose conversations: the root manager's, or one task's manager's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Root,
    Task(TaskId),
}

impl Scope {
    pub fn task_id(self) -> Option<TaskId> {
        match self {
            Scope::Root => None,
            Scope::Task(id) => Some(id),
        }
    }
}

/// One conversation with a manager.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    /// Chosen by the caller, so that it can be Claude Code's own session id.
    pub id: String,
    pub task_id: Option<TaskId>,
    pub created_at: DateTime<Utc>,
    /// Whether the manager has said or done anything in it yet.
    pub has_replies: bool,
}

// Must match the CHECK constraint on chat_messages.role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Role {
    User,
    Manager,
    /// Something the manager did; the body is the command it ran.
    Tool,
    /// Said by another manager: the root manager in a task's conversation, a task's
    /// manager in the root manager's.
    Peer,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Message {
    pub id: MessageId,
    pub session_id: String,
    pub role: Role,
    pub body: String,
    /// For a tool message: the tool that was used.
    pub tool_name: Option<String>,
    /// For a tool message: the tool's input as JSON text, which core does not look into.
    pub tool_input: Option<String>,
    /// For a tool message: Claude Code's id for the call.
    pub tool_use_id: Option<String>,
    /// For a tool message: what the tool returned, once it has.
    pub tool_output: Option<String>,
    pub tool_failed: bool,
    /// For a peer message: the task whose manager said it, when it was not the root manager.
    pub from_task_id: Option<TaskId>,
    pub created_at: DateTime<Utc>,
}

/// A tool the manager used, to be recorded as a message.
#[derive(Debug, Clone, Copy)]
pub struct ToolCall<'a> {
    /// Claude Code's id for the call, by which its output is attached later.
    pub id: &'a str,
    pub name: &'a str,
    /// The tool's input as JSON text.
    pub input: &'a str,
    /// What it did, in one line.
    pub summary: &'a str,
}

#[derive(Clone)]
pub struct ChatService {
    pool: SqlitePool,
}

impl ChatService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Starts a new conversation, which becomes the scope's current one.
    pub async fn start_session(&self, scope: Scope, id: &str) -> Result<Session> {
        let mut conn = self.pool.acquire().await?;
        insert_session(&mut conn, id, scope.task_id())
            .await
            .map_err(|err| match (&err, scope) {
                (sqlx::Error::Database(db), Scope::Task(task)) if db.is_foreign_key_violation() => {
                    Error::TaskNotFound(task.0.to_string())
                }
                _ => err.into(),
            })
    }

    /// The scope's most recent conversation, if it has had one.
    pub async fn current_session(&self, scope: Scope) -> Result<Option<Session>> {
        let mut conn = self.pool.acquire().await?;
        Ok(find_current_session(&mut conn, scope.task_id()).await?)
    }

    pub async fn append(&self, session_id: &str, role: Role, body: &str) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        Ok(insert(&mut conn, session_id, role, body, None, None).await?)
    }

    /// Records what the manager of `from` said to the manager this conversation is with.
    pub async fn append_peer(&self, session_id: &str, from: Scope, body: &str) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        Ok(insert(
            &mut conn,
            session_id,
            Role::Peer,
            body,
            None,
            from.task_id(),
        )
        .await?)
    }

    /// Records something the manager did.
    pub async fn append_tool(&self, session_id: &str, call: ToolCall<'_>) -> Result<Message> {
        let mut conn = self.pool.acquire().await?;
        Ok(insert(
            &mut conn,
            session_id,
            Role::Tool,
            call.summary,
            Some(call),
            None,
        )
        .await?)
    }

    /// Attaches a tool's result to the message that recorded its call. Does nothing when
    /// the call is not known.
    pub async fn set_tool_output(
        &self,
        session_id: &str,
        tool_use_id: &str,
        output: &str,
        failed: bool,
    ) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Ok(update_tool_output(&mut conn, session_id, tool_use_id, output, failed).await?)
    }

    /// The messages of one conversation, oldest first.
    pub async fn history(&self, session_id: &str) -> Result<Vec<Message>> {
        let mut conn = self.pool.acquire().await?;
        Ok(list_by_id(&mut conn, session_id).await?)
    }
}

async fn insert_session(
    conn: &mut SqliteConnection,
    id: &str,
    task_id: Option<TaskId>,
) -> sqlx::Result<Session> {
    sqlx::query_as(
        "INSERT INTO chat_sessions (id, task_id) VALUES (?, ?) \
         RETURNING id, task_id, created_at, false AS has_replies",
    )
    .bind(id)
    .bind(task_id)
    .fetch_one(conn)
    .await
}

async fn find_current_session(
    conn: &mut SqliteConnection,
    task_id: Option<TaskId>,
) -> sqlx::Result<Option<Session>> {
    // `IS` also matches when both sides are null, which `=` does not.
    sqlx::query_as(
        "SELECT id, task_id, created_at, \
         EXISTS (SELECT 1 FROM chat_messages WHERE session_id = chat_sessions.id AND role IN ('manager', 'tool')) \
         AS has_replies \
         FROM chat_sessions WHERE task_id IS ? ORDER BY rowid DESC LIMIT 1",
    )
    .bind(task_id)
    .fetch_optional(conn)
    .await
}

async fn insert(
    conn: &mut SqliteConnection,
    session_id: &str,
    role: Role,
    body: &str,
    tool: Option<ToolCall<'_>>,
    from_task: Option<TaskId>,
) -> sqlx::Result<Message> {
    sqlx::query_as(
        "INSERT INTO chat_messages \
         (session_id, role, body, tool_name, tool_input, tool_use_id, from_task_id) \
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(session_id)
    .bind(role)
    .bind(body)
    .bind(tool.map(|tool| tool.name))
    .bind(tool.map(|tool| tool.input))
    .bind(tool.map(|tool| tool.id))
    .bind(from_task)
    .fetch_one(conn)
    .await
}

async fn update_tool_output(
    conn: &mut SqliteConnection,
    session_id: &str,
    tool_use_id: &str,
    output: &str,
    failed: bool,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE chat_messages SET tool_output = ?, tool_failed = ? \
         WHERE session_id = ? AND tool_use_id = ?",
    )
    .bind(output)
    .bind(failed)
    .bind(session_id)
    .bind(tool_use_id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn list_by_id(conn: &mut SqliteConnection, session_id: &str) -> sqlx::Result<Vec<Message>> {
    sqlx::query_as("SELECT * FROM chat_messages WHERE session_id = ? ORDER BY id")
        .bind(session_id)
        .fetch_all(conn)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::{NewTask, TaskService};

    async fn services() -> (ChatService, TaskService) {
        let pool = crate::db::test_pool().await;
        (ChatService::new(pool.clone()), TaskService::new(pool))
    }

    async fn task(tasks: &TaskService, title: &str) -> TaskId {
        let new = NewTask {
            title: title.to_owned(),
            ..NewTask::default()
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        tasks.create(new, today).await.unwrap().id
    }

    async fn current_id(chat: &ChatService, scope: Scope) -> Option<String> {
        let session = chat.current_session(scope).await.unwrap();
        session.map(|session| session.id)
    }

    #[tokio::test]
    async fn history_returns_one_conversation_oldest_first() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        chat.start_session(Scope::Root, "b").await.unwrap();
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
    async fn a_tool_call_keeps_its_name_and_input() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        let call = ToolCall {
            id: "toolu_1",
            name: "Bash",
            input: r#"{"command":"spool queue"}"#,
            summary: "spool queue",
        };

        chat.append_tool("a", call).await.unwrap();
        let said = chat.append("a", Role::Manager, "Done.").await.unwrap();
        let history = chat.history("a").await.unwrap();

        assert_eq!(history[0].role, Role::Tool);
        assert_eq!(history[0].body, "spool queue");
        assert_eq!(history[0].tool_name.as_deref(), Some("Bash"));
        assert_eq!(history[0].tool_input.as_deref(), Some(call.input));
        assert_eq!(said.tool_name, None);
    }

    #[tokio::test]
    async fn a_tool_output_is_attached_to_its_call() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        let call = ToolCall {
            id: "toolu_1",
            name: "Bash",
            input: "{}",
            summary: "cargo test",
        };
        chat.append_tool("a", call).await.unwrap();
        chat.append_tool(
            "a",
            ToolCall {
                id: "toolu_2",
                ..call
            },
        )
        .await
        .unwrap();

        chat.set_tool_output("a", "toolu_2", "1 failed", true)
            .await
            .unwrap();
        chat.set_tool_output("a", "unknown", "ignored", false)
            .await
            .unwrap();
        let history = chat.history("a").await.unwrap();

        assert_eq!(history[0].tool_output, None);
        assert!(!history[0].tool_failed);
        assert_eq!(history[1].tool_output.as_deref(), Some("1 failed"));
        assert!(history[1].tool_failed);
    }

    #[tokio::test]
    async fn append_trims_the_body_and_rejects_an_empty_one() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();

        let message = chat.append("a", Role::User, "  hello \n").await.unwrap();
        let empty = chat.append("a", Role::User, "  \n").await;

        assert_eq!(message.body, "hello");
        assert!(matches!(empty, Err(Error::EmptyMessage)));
    }

    #[tokio::test]
    async fn each_scope_has_its_own_current_session() {
        let (chat, tasks) = services().await;
        let export = Scope::Task(task(&tasks, "export").await);
        let billing = Scope::Task(task(&tasks, "billing").await);
        assert!(chat.current_session(Scope::Root).await.unwrap().is_none());

        chat.start_session(Scope::Root, "root-1").await.unwrap();
        chat.start_session(export, "export-1").await.unwrap();
        chat.start_session(Scope::Root, "root-2").await.unwrap();

        assert_eq!(
            current_id(&chat, Scope::Root).await.as_deref(),
            Some("root-2")
        );
        assert_eq!(current_id(&chat, export).await.as_deref(), Some("export-1"));
        assert_eq!(current_id(&chat, billing).await, None);
    }

    #[tokio::test]
    async fn a_session_has_replies_once_the_manager_has_answered() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        chat.append("a", Role::User, "hello").await.unwrap();
        let asked = chat.current_session(Scope::Root).await.unwrap().unwrap();

        chat.append("a", Role::Manager, "hi").await.unwrap();
        let answered = chat.current_session(Scope::Root).await.unwrap().unwrap();

        assert!(!asked.has_replies);
        assert!(answered.has_replies);
    }

    #[tokio::test]
    async fn a_peer_message_names_the_task_whose_manager_said_it() {
        let (chat, tasks) = services().await;
        let export = task(&tasks, "export").await;
        chat.start_session(Scope::Root, "root-1").await.unwrap();
        chat.start_session(Scope::Task(export), "export-1")
            .await
            .unwrap();

        let told = chat
            .append_peer("export-1", Scope::Root, "ship it")
            .await
            .unwrap();
        let reported = chat
            .append_peer("root-1", Scope::Task(export), "Shipped.")
            .await
            .unwrap();
        let unanswered = chat.current_session(Scope::Root).await.unwrap().unwrap();

        assert_eq!(told.role, Role::Peer);
        assert_eq!(told.from_task_id, None);
        assert_eq!(reported.from_task_id, Some(export));
        assert!(!unanswered.has_replies);

        tasks.delete("1").await.unwrap();
        let history = chat.history("root-1").await.unwrap();
        assert_eq!(history[0].body, "Shipped.");
        assert_eq!(history[0].from_task_id, None);
    }

    #[tokio::test]
    async fn sessions_need_an_existing_task_and_go_with_it() {
        let (chat, tasks) = services().await;
        let missing = chat.start_session(Scope::Task(TaskId(42)), "x").await;
        assert!(matches!(missing, Err(Error::TaskNotFound(_))));

        let export = Scope::Task(task(&tasks, "export").await);
        chat.start_session(export, "export-1").await.unwrap();
        chat.append("export-1", Role::User, "hello").await.unwrap();
        tasks.delete("1").await.unwrap();

        assert!(chat.current_session(export).await.unwrap().is_none());
        assert!(chat.history("export-1").await.unwrap().is_empty());
    }
}
