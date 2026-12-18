use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::items::ItemId;
use crate::standalone::StandaloneId;
use crate::tasks::TaskId;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct MessageId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct ImageId(pub i64);

/// The most images one message may carry.
pub const MAX_IMAGES: usize = 6;
/// The largest image accepted, which is also the largest Claude takes.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// The image formats Claude reads.
// Must match the CHECK constraint on chat_images.media_type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum MediaType {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl MediaType {
    /// The format of an image file, told by the bytes it starts with.
    fn of(data: &[u8]) -> Option<Self> {
        match data {
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(Self::Png),
            [0xff, 0xd8, 0xff, ..] => Some(Self::Jpeg),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Some(Self::Webp),
            _ => None,
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// An image to attach to a message. One exists only if its format and size are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImage {
    media_type: MediaType,
    data: Vec<u8>,
}

impl NewImage {
    /// Takes the bytes of an image file. The format is read from them, not declared.
    pub fn new(data: Vec<u8>) -> Result<Self> {
        if data.len() > MAX_IMAGE_BYTES {
            return Err(Error::ImageTooLarge);
        }
        let media_type = MediaType::of(&data).ok_or(Error::UnsupportedImage)?;
        Ok(Self { media_type, data })
    }

    pub fn media_type(&self) -> MediaType {
        self.media_type
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// An image attached to a message.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Image {
    pub id: ImageId,
    pub media_type: MediaType,
    pub data: Vec<u8>,
}

/// Whose conversations: the root manager's, one task's manager's, or those of a standalone
/// chat, which belongs to no task and is no manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Root,
    Task(TaskId),
    Standalone(StandaloneId),
}

impl Scope {
    pub fn task_id(self) -> Option<TaskId> {
        match self {
            Scope::Task(id) => Some(id),
            Scope::Root | Scope::Standalone(_) => None,
        }
    }

    pub fn standalone_id(self) -> Option<StandaloneId> {
        match self {
            Scope::Standalone(id) => Some(id),
            Scope::Root | Scope::Task(_) => None,
        }
    }

    // A scope as the tables hold it: two columns, of which at most one is set.
    fn of(task: Option<TaskId>, standalone: Option<StandaloneId>) -> Self {
        match (task, standalone) {
            (Some(task), _) => Scope::Task(task),
            (None, Some(standalone)) => Scope::Standalone(standalone),
            (None, None) => Scope::Root,
        }
    }

    // What a row that refers to a task or a chat that does not exist was refused for.
    fn missing(self, err: sqlx::Error) -> Error {
        let refused = matches!(&err, sqlx::Error::Database(db) if db.is_foreign_key_violation());
        match self {
            Scope::Task(task) if refused => Error::TaskNotFound(task.0.to_string()),
            Scope::Standalone(chat) if refused => Error::ChatNotFound(chat.0),
            _ => err.into(),
        }
    }
}

/// What the user has not seen yet in a conversation they were not reading.
// Must match the CHECK constraint on chat_sessions.unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Unread {
    /// The manager finished a turn.
    Finished,
    /// A turn ended in an error.
    Failed,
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

/// How full a conversation's context is, as Claude Code last counted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct ContextUsage {
    /// The tokens the conversation takes up.
    #[sqlx(rename = "context_tokens")]
    pub tokens: i64,
    /// The size of the window it has to fit in. Claude Code summarises a conversation
    /// shortly before it is full.
    #[sqlx(rename = "context_window")]
    pub window: i64,
}

/// What a manager, or a standalone chat, runs on, kept so that it holds across restarts of
/// the daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct ManagerModel {
    /// What the user asked for, such as `opus`; `None` while Claude Code decides.
    pub chosen: Option<String>,
    /// The full name of the model Claude Code last said it runs on.
    pub reported: Option<String>,
    /// The reasoning level the user asked for, such as `high`; `None` while Claude Code
    /// decides.
    pub chosen_effort: Option<String>,
    /// The level Claude Code last said it works at; `None` too for a model without levels.
    pub reported_effort: Option<String>,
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

/// How a subagent of a manager ended.
// Must match the CHECK constraint on chat_messages.subagent_end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum SubagentEnd {
    Finished,
    Failed,
    Stopped,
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
    /// For a user message: whether the user said it by handling a request in the queue
    /// rather than by typing it in the chat.
    pub from_queue: bool,
    /// Set on a message that records the end of one of the manager's subagents, whose
    /// report is the body. Its role is `Peer`: the table's roles cannot grow without
    /// rebuilding it.
    pub subagent_end: Option<SubagentEnd>,
    /// The agent's id for a subagent: the one that ended, or on a tool message the one
    /// the call started.
    pub subagent_id: Option<String>,
    /// For the end of a subagent: what it was for, in the manager's words.
    pub subagent_description: Option<String>,
    /// For the end of a subagent: the item it worked on, when that was known.
    pub subagent_item_id: Option<ItemId>,
    /// For the end of a subagent: the model it ran on, when that was known.
    pub subagent_model: Option<String>,
    /// Whether this is the first thing the manager said or did in a turn its agent
    /// started by itself, which no message of anyone's comes before.
    pub starts_turn: bool,
    pub created_at: DateTime<Utc>,
    // Not a column: filled from chat_images. The images themselves are read one by one.
    #[sqlx(skip)]
    pub images: Vec<ImageId>,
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

/// A subagent of the manager that ended, to be recorded as a message.
#[derive(Debug, Clone, Copy)]
pub struct EndedSubagent<'a> {
    /// The agent's id for it.
    pub id: &'a str,
    pub description: &'a str,
    pub item: Option<ItemId>,
    /// The model it ran on, as its agent names it, or the one that was asked for when
    /// it never answered.
    pub model: Option<&'a str>,
    pub end: SubagentEnd,
    /// What it told the manager, which may be nothing.
    pub report: &'a str,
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
        insert_session(&mut conn, id, scope)
            .await
            .map_err(|err| scope.missing(err))
    }

    /// The scope's most recent conversation, if it has had one.
    pub async fn current_session(&self, scope: Scope) -> Result<Option<Session>> {
        let mut conn = self.pool.acquire().await?;
        Ok(find_current_session(&mut conn, scope).await?)
    }

    /// How full the conversation's context was when last saved, if it ever was.
    pub async fn context(&self, session_id: &str) -> Result<Option<ContextUsage>> {
        let mut conn = self.pool.acquire().await?;
        Ok(find_context(&mut conn, session_id).await?)
    }

    pub async fn save_context(&self, session_id: &str, context: ContextUsage) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Ok(update_context(&mut conn, session_id, context).await?)
    }

    /// Marks the conversation as holding something the user has not seen. A later mark
    /// replaces an earlier one.
    pub async fn mark_unread(&self, session_id: &str, unread: Unread) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Ok(update_unread(&mut conn, session_id, unread).await?)
    }

    /// Clears the mark of the scope's current conversation. Says whether there was one.
    pub async fn mark_seen(&self, scope: Scope) -> Result<bool> {
        let mut conn = self.pool.acquire().await?;
        Ok(clear_unread(&mut conn, scope).await?)
    }

    /// The scopes whose current conversation holds something the user has not seen. A
    /// closed standalone chat is not among them.
    pub async fn unread(&self) -> Result<Vec<(Scope, Unread)>> {
        let mut conn = self.pool.acquire().await?;
        let marks = list_unread(&mut conn).await?;
        Ok(marks
            .into_iter()
            .map(|(task, standalone, unread)| (Scope::of(task, standalone), unread))
            .collect())
    }

    /// What the scope's manager runs on, as far as it was ever saved.
    pub async fn model(&self, scope: Scope) -> Result<ManagerModel> {
        let mut conn = self.pool.acquire().await?;
        let model = find_model(&mut conn, scope).await?;
        Ok(model.unwrap_or_default())
    }

    pub async fn save_model(&self, scope: Scope, model: &ManagerModel) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        upsert_model(&mut conn, scope, model)
            .await
            .map_err(|err| scope.missing(err))
    }

    pub async fn append(&self, session_id: &str, role: Role, body: &str) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        Ok(insert(&mut conn, session_id, role, body, None, None, false).await?)
    }

    /// Records what the manager said. `starts_turn` says that it is the first thing the
    /// manager says or does in a turn its agent started by itself.
    pub async fn append_reply(
        &self,
        session_id: &str,
        body: &str,
        starts_turn: bool,
    ) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        let role = Role::Manager;
        Ok(insert(&mut conn, session_id, role, body, None, None, starts_turn).await?)
    }

    /// Records what the user let the manager know by handling a request in the queue.
    pub async fn append_from_queue(&self, session_id: &str, body: &str) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() {
            return Err(Error::EmptyMessage);
        }
        let mut conn = self.pool.acquire().await?;
        Ok(insert_from_queue(&mut conn, session_id, body).await?)
    }

    /// Records what the user said, with the images attached to it. The text may be empty
    /// when there are images.
    pub async fn append_user(
        &self,
        session_id: &str,
        body: &str,
        images: &[NewImage],
    ) -> Result<Message> {
        let body = body.trim();
        if body.is_empty() && images.is_empty() {
            return Err(Error::EmptyMessage);
        }
        if images.len() > MAX_IMAGES {
            return Err(Error::TooManyImages);
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut message = insert(&mut tx, session_id, Role::User, body, None, None, false).await?;
        for image in images {
            let id = insert_image(&mut tx, message.id, image).await?;
            message.images.push(id);
        }
        tx.commit().await?;
        Ok(message)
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
            false,
        )
        .await?)
    }

    /// Records something the manager did. `starts_turn` is as in `append_reply`.
    pub async fn append_tool(
        &self,
        session_id: &str,
        call: ToolCall<'_>,
        starts_turn: bool,
    ) -> Result<Message> {
        let mut conn = self.pool.acquire().await?;
        Ok(insert(
            &mut conn,
            session_id,
            Role::Tool,
            call.summary,
            Some(call),
            None,
            starts_turn,
        )
        .await?)
    }

    /// Records that a subagent of the manager ended. An item that no longer exists is
    /// left out.
    pub async fn append_subagent_end(
        &self,
        session_id: &str,
        ended: EndedSubagent<'_>,
    ) -> Result<Message> {
        let mut conn = self.pool.acquire().await?;
        match insert_subagent_end(&mut conn, session_id, ended).await {
            Err(sqlx::Error::Database(err)) if err.is_foreign_key_violation() => {
                let ended = EndedSubagent {
                    item: None,
                    ..ended
                };
                Ok(insert_subagent_end(&mut conn, session_id, ended).await?)
            }
            inserted => Ok(inserted?),
        }
    }

    /// Notes on the message of a tool call which subagent the call started. Does nothing
    /// when the call is not known.
    pub async fn set_started_subagent(
        &self,
        session_id: &str,
        tool_use_id: &str,
        subagent_id: &str,
    ) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Ok(update_started_subagent(&mut conn, session_id, tool_use_id, subagent_id).await?)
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
        let mut messages = list_by_id(&mut conn, session_id).await?;
        let images = list_image_ids(&mut conn, session_id).await?;
        for message in &mut messages {
            message.images = images
                .iter()
                .filter(|(message_id, _)| *message_id == message.id)
                .map(|(_, image)| *image)
                .collect();
        }
        Ok(messages)
    }

    pub async fn image(&self, id: ImageId) -> Result<Image> {
        let mut conn = self.pool.acquire().await?;
        find_image(&mut conn, id)
            .await?
            .ok_or(Error::ImageNotFound(id.0))
    }
}

async fn insert_session(
    conn: &mut SqliteConnection,
    id: &str,
    scope: Scope,
) -> sqlx::Result<Session> {
    sqlx::query_as(
        "INSERT INTO chat_sessions (id, task_id, standalone_id) VALUES (?, ?, ?) \
         RETURNING id, task_id, created_at, false AS has_replies",
    )
    .bind(id)
    .bind(scope.task_id())
    .bind(scope.standalone_id())
    .fetch_one(conn)
    .await
}

// The scope of a row is told by two columns, both null for the root manager. `IS` also
// matches when both sides are null, which `=` does not.
async fn find_current_session(
    conn: &mut SqliteConnection,
    scope: Scope,
) -> sqlx::Result<Option<Session>> {
    sqlx::query_as(
        "SELECT id, task_id, created_at, \
         EXISTS (SELECT 1 FROM chat_messages WHERE session_id = chat_sessions.id AND role IN ('manager', 'tool')) \
         AS has_replies \
         FROM chat_sessions WHERE task_id IS ? AND standalone_id IS ? \
         ORDER BY rowid DESC LIMIT 1",
    )
    .bind(scope.task_id())
    .bind(scope.standalone_id())
    .fetch_optional(conn)
    .await
}

async fn find_context(
    conn: &mut SqliteConnection,
    session_id: &str,
) -> sqlx::Result<Option<ContextUsage>> {
    sqlx::query_as(
        "SELECT context_tokens, context_window FROM chat_sessions \
         WHERE id = ? AND context_tokens IS NOT NULL AND context_window IS NOT NULL",
    )
    .bind(session_id)
    .fetch_optional(conn)
    .await
}

async fn update_context(
    conn: &mut SqliteConnection,
    session_id: &str,
    context: ContextUsage,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE chat_sessions SET context_tokens = ?, context_window = ? WHERE id = ?")
        .bind(context.tokens)
        .bind(context.window)
        .bind(session_id)
        .execute(conn)
        .await?;
    Ok(())
}

async fn update_unread(
    conn: &mut SqliteConnection,
    session_id: &str,
    unread: Unread,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE chat_sessions SET unread = ? WHERE id = ?")
        .bind(unread)
        .bind(session_id)
        .execute(conn)
        .await?;
    Ok(())
}

async fn clear_unread(conn: &mut SqliteConnection, scope: Scope) -> sqlx::Result<bool> {
    let cleared = sqlx::query(
        "UPDATE chat_sessions SET unread = NULL WHERE unread IS NOT NULL \
         AND rowid = (SELECT max(rowid) FROM chat_sessions \
                      WHERE task_id IS ? AND standalone_id IS ?)",
    )
    .bind(scope.task_id())
    .bind(scope.standalone_id())
    .execute(conn)
    .await?;
    Ok(cleared.rows_affected() > 0)
}

async fn list_unread(
    conn: &mut SqliteConnection,
) -> sqlx::Result<Vec<(Option<TaskId>, Option<StandaloneId>, Unread)>> {
    sqlx::query_as(
        "SELECT task_id, standalone_id, unread FROM chat_sessions AS current \
         WHERE unread IS NOT NULL \
         AND rowid = (SELECT max(rowid) FROM chat_sessions WHERE task_id IS current.task_id \
                      AND standalone_id IS current.standalone_id) \
         AND NOT EXISTS (SELECT 1 FROM standalone_chats \
                         WHERE id = current.standalone_id AND closed_at IS NOT NULL)",
    )
    .fetch_all(conn)
    .await
}

async fn find_model(
    conn: &mut SqliteConnection,
    scope: Scope,
) -> sqlx::Result<Option<ManagerModel>> {
    sqlx::query_as(
        "SELECT chosen, reported, chosen_effort, reported_effort FROM manager_models \
         WHERE task_id IS ? AND standalone_id IS ?",
    )
    .bind(scope.task_id())
    .bind(scope.standalone_id())
    .fetch_optional(conn)
    .await
}

pub(crate) async fn upsert_model(
    conn: &mut SqliteConnection,
    scope: Scope,
    model: &ManagerModel,
) -> sqlx::Result<()> {
    // The conflict is on the index that keeps one row per chat.
    sqlx::query(
        "INSERT INTO manager_models \
         (task_id, standalone_id, chosen, reported, chosen_effort, reported_effort) \
         VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT (coalesce(task_id, 0), coalesce(standalone_id, 0)) \
         DO UPDATE SET chosen = excluded.chosen, reported = excluded.reported, \
         chosen_effort = excluded.chosen_effort, reported_effort = excluded.reported_effort",
    )
    .bind(scope.task_id())
    .bind(scope.standalone_id())
    .bind(&model.chosen)
    .bind(&model.reported)
    .bind(&model.chosen_effort)
    .bind(&model.reported_effort)
    .execute(conn)
    .await?;
    Ok(())
}

async fn insert(
    conn: &mut SqliteConnection,
    session_id: &str,
    role: Role,
    body: &str,
    tool: Option<ToolCall<'_>>,
    from_task: Option<TaskId>,
    starts_turn: bool,
) -> sqlx::Result<Message> {
    sqlx::query_as(
        "INSERT INTO chat_messages \
         (session_id, role, body, tool_name, tool_input, tool_use_id, from_task_id, starts_turn) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(session_id)
    .bind(role)
    .bind(body)
    .bind(tool.map(|tool| tool.name))
    .bind(tool.map(|tool| tool.input))
    .bind(tool.map(|tool| tool.id))
    .bind(from_task)
    .bind(starts_turn)
    .fetch_one(conn)
    .await
}

async fn insert_from_queue(
    conn: &mut SqliteConnection,
    session_id: &str,
    body: &str,
) -> sqlx::Result<Message> {
    sqlx::query_as(
        "INSERT INTO chat_messages (session_id, role, body, from_queue) \
         VALUES (?, ?, ?, true) RETURNING *",
    )
    .bind(session_id)
    .bind(Role::User)
    .bind(body)
    .fetch_one(conn)
    .await
}

async fn insert_subagent_end(
    conn: &mut SqliteConnection,
    session_id: &str,
    ended: EndedSubagent<'_>,
) -> sqlx::Result<Message> {
    sqlx::query_as(
        "INSERT INTO chat_messages (session_id, role, body, subagent_end, subagent_id, \
         subagent_description, subagent_item_id, subagent_model) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(session_id)
    .bind(Role::Peer)
    .bind(ended.report.trim())
    .bind(ended.end)
    .bind(ended.id)
    .bind(ended.description)
    .bind(ended.item)
    .bind(ended.model)
    .fetch_one(conn)
    .await
}

async fn update_started_subagent(
    conn: &mut SqliteConnection,
    session_id: &str,
    tool_use_id: &str,
    subagent_id: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE chat_messages SET subagent_id = ? WHERE session_id = ? AND tool_use_id = ?",
    )
    .bind(subagent_id)
    .bind(session_id)
    .bind(tool_use_id)
    .execute(conn)
    .await?;
    Ok(())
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

async fn insert_image(
    conn: &mut SqliteConnection,
    message_id: MessageId,
    image: &NewImage,
) -> sqlx::Result<ImageId> {
    sqlx::query_scalar(
        "INSERT INTO chat_images (message_id, media_type, data) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(message_id)
    .bind(image.media_type)
    .bind(&image.data)
    .fetch_one(conn)
    .await
}

async fn list_image_ids(
    conn: &mut SqliteConnection,
    session_id: &str,
) -> sqlx::Result<Vec<(MessageId, ImageId)>> {
    sqlx::query_as(
        "SELECT message_id, chat_images.id FROM chat_images \
         JOIN chat_messages ON chat_messages.id = message_id \
         WHERE session_id = ? ORDER BY chat_images.id",
    )
    .bind(session_id)
    .fetch_all(conn)
    .await
}

async fn find_image(conn: &mut SqliteConnection, id: ImageId) -> sqlx::Result<Option<Image>> {
    sqlx::query_as("SELECT id, media_type, data FROM chat_images WHERE id = ?")
        .bind(id)
        .fetch_optional(conn)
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
    async fn a_conversation_stays_unread_until_it_is_seen() {
        let (chat, tasks) = services().await;
        let export = Scope::Task(task(&tasks, "export").await);
        chat.start_session(Scope::Root, "root-1").await.unwrap();
        chat.start_session(export, "export-1").await.unwrap();
        assert_eq!(chat.unread().await.unwrap(), []);
        assert!(!chat.mark_seen(export).await.unwrap());

        chat.mark_unread("root-1", Unread::Finished).await.unwrap();
        chat.mark_unread("export-1", Unread::Finished)
            .await
            .unwrap();
        chat.mark_unread("export-1", Unread::Failed).await.unwrap();
        let mut unread = chat.unread().await.unwrap();
        unread.sort_by_key(|(scope, _)| scope.task_id().map(|id| id.0));
        assert_eq!(
            unread,
            [(Scope::Root, Unread::Finished), (export, Unread::Failed)]
        );

        assert!(chat.mark_seen(export).await.unwrap());
        assert!(!chat.mark_seen(export).await.unwrap());
        assert_eq!(
            chat.unread().await.unwrap(),
            [(Scope::Root, Unread::Finished)]
        );
    }

    #[tokio::test]
    async fn a_new_conversation_has_nothing_unread() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "first").await.unwrap();
        chat.mark_unread("first", Unread::Finished).await.unwrap();

        chat.start_session(Scope::Root, "second").await.unwrap();

        assert_eq!(chat.unread().await.unwrap(), []);
        assert!(!chat.mark_seen(Scope::Root).await.unwrap());
    }

    #[tokio::test]
    async fn each_manager_keeps_the_model_it_runs_on() {
        let (chat, tasks) = services().await;
        let task = task(&tasks, "export").await;
        let export = Scope::Task(task);
        let nothing = ManagerModel::default();
        assert_eq!(chat.model(Scope::Root).await.unwrap(), nothing);

        let default = ManagerModel {
            reported: Some("claude-test-1".into()),
            reported_effort: Some("medium".into()),
            ..ManagerModel::default()
        };
        let quick = ManagerModel {
            chosen: Some("quick".into()),
            reported: Some("claude-quick-test".into()),
            chosen_effort: Some("high".into()),
            reported_effort: Some("high".into()),
        };
        chat.save_model(Scope::Root, &quick).await.unwrap();
        chat.save_model(Scope::Root, &default).await.unwrap();
        chat.save_model(export, &quick).await.unwrap();

        assert_eq!(chat.model(Scope::Root).await.unwrap(), default);
        assert_eq!(chat.model(export).await.unwrap(), quick);

        tasks.delete(&task.0.to_string()).await.unwrap();
        assert_eq!(chat.model(export).await.unwrap(), nothing);
        let saved = chat.save_model(export, &quick).await;
        assert!(matches!(saved, Err(Error::TaskNotFound(_))), "{saved:?}");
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

        chat.append_tool("a", call, false).await.unwrap();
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
        chat.append_tool("a", call, false).await.unwrap();
        chat.append_tool(
            "a",
            ToolCall {
                id: "toolu_2",
                ..call
            },
            false,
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

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest";

    #[test]
    fn an_image_is_told_by_its_first_bytes() {
        let format = |data: &[u8]| NewImage::new(data.to_vec()).map(|image| image.media_type());

        assert_eq!(format(PNG).unwrap(), MediaType::Png);
        assert_eq!(format(b"\xff\xd8\xff\xe0").unwrap(), MediaType::Jpeg);
        assert_eq!(format(b"GIF89a...").unwrap(), MediaType::Gif);
        assert_eq!(format(b"RIFF\x10\0\0\0WEBPVP8 ").unwrap(), MediaType::Webp);
        assert!(matches!(format(b"BM bitmap"), Err(Error::UnsupportedImage)));
        assert!(matches!(format(b""), Err(Error::UnsupportedImage)));

        let mut large = PNG.to_vec();
        large.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(matches!(NewImage::new(large), Err(Error::ImageTooLarge)));
    }

    #[tokio::test]
    async fn a_message_keeps_its_images() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        let png = NewImage::new(PNG.to_vec()).unwrap();
        let gif = NewImage::new(b"GIF87a...".to_vec()).unwrap();

        chat.append("a", Role::User, "no image").await.unwrap();
        let sent = chat
            .append_user("a", " look ", &[png.clone(), gif])
            .await
            .unwrap();
        let alone = chat.append_user("a", "", &[png]).await.unwrap();
        let history = chat.history("a").await.unwrap();

        assert_eq!(sent.body, "look");
        assert_eq!(sent.images.len(), 2);
        assert_eq!(alone.body, "");
        assert!(history[0].images.is_empty());
        assert_eq!(history[1].images, sent.images);
        assert_eq!(history[2].images, alone.images);
        let image = chat.image(sent.images[1]).await.unwrap();
        assert_eq!(image.media_type, MediaType::Gif);
        assert_eq!(image.data, b"GIF87a...");
    }

    #[tokio::test]
    async fn a_message_needs_text_or_an_image_and_not_too_many() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        let png = NewImage::new(PNG.to_vec()).unwrap();

        let empty = chat.append_user("a", "  ", &[]).await;
        let crowded = chat
            .append_user("a", "look", &vec![png; MAX_IMAGES + 1])
            .await;

        assert!(matches!(empty, Err(Error::EmptyMessage)));
        assert!(matches!(crowded, Err(Error::TooManyImages)));
        assert!(chat.history("a").await.unwrap().is_empty());
        assert!(matches!(
            chat.image(ImageId(1)).await,
            Err(Error::ImageNotFound(1))
        ));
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
    async fn a_context_count_belongs_to_one_session() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();
        assert_eq!(chat.context("a").await.unwrap(), None);

        let counted = ContextUsage {
            tokens: 84_000,
            window: 200_000,
        };
        chat.save_context("a", counted).await.unwrap();
        chat.start_session(Scope::Root, "b").await.unwrap();

        assert_eq!(chat.context("a").await.unwrap(), Some(counted));
        assert_eq!(chat.context("b").await.unwrap(), None);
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
    async fn a_message_from_the_queue_is_the_users_and_marked() {
        let (chat, _) = services().await;
        chat.start_session(Scope::Root, "a").await.unwrap();

        chat.append("a", Role::User, "typed").await.unwrap();
        chat.append_from_queue("a", " handled ").await.unwrap();
        let empty = chat.append_from_queue("a", " ").await;
        let history = chat.history("a").await.unwrap();

        assert!(matches!(empty, Err(Error::EmptyMessage)));
        assert_eq!(history.len(), 2);
        assert!(!history[0].from_queue);
        assert_eq!(history[1].role, Role::User);
        assert_eq!(history[1].body, "handled");
        assert!(history[1].from_queue);
    }

    #[tokio::test]
    async fn the_end_of_a_subagent_is_kept_with_its_report_and_its_item() {
        use crate::items::{ItemService, NewItem};

        let pool = crate::db::test_pool().await;
        let chat = ChatService::new(pool.clone());
        let tasks = TaskService::new(pool.clone());
        let items = ItemService::new(pool);
        let export = task(&tasks, "export").await;
        let new = NewItem {
            title: "Add the endpoint".into(),
            task: export.0.to_string(),
        };
        let item = items.create(new).await.unwrap().id;
        chat.start_session(Scope::Task(export), "a").await.unwrap();
        let call = ToolCall {
            id: "toolu_1",
            name: "Agent",
            input: "{}",
            summary: "Agent",
        };
        chat.append_tool("a", call, false).await.unwrap();
        let ended = EndedSubagent {
            id: "a1",
            description: "#1 Add the endpoint",
            item: Some(item),
            model: Some("claude-quick-test"),
            end: SubagentEnd::Failed,
            report: " It does not build. ",
        };

        chat.set_started_subagent("a", "toolu_1", "a1")
            .await
            .unwrap();
        chat.append_subagent_end("a", ended).await.unwrap();
        let silent = EndedSubagent {
            id: "a2",
            item: Some(ItemId(99)),
            model: None,
            end: SubagentEnd::Stopped,
            report: "",
            ..ended
        };
        chat.append_subagent_end("a", silent).await.unwrap();
        chat.append_reply("a", "It failed.", true).await.unwrap();
        chat.append_reply("a", "I will try again.", false)
            .await
            .unwrap();
        let empty = chat.append_reply("a", " ", true).await;
        assert!(matches!(empty, Err(Error::EmptyMessage)));
        let history = chat.history("a").await.unwrap();

        assert_eq!(history[0].subagent_id.as_deref(), Some("a1"));
        assert_eq!(history[0].subagent_end, None);
        assert_eq!(history[1].role, Role::Peer);
        assert_eq!(history[1].body, "It does not build.");
        assert_eq!(history[1].subagent_end, Some(SubagentEnd::Failed));
        assert_eq!(history[1].subagent_id.as_deref(), Some("a1"));
        assert_eq!(
            history[1].subagent_description.as_deref(),
            Some("#1 Add the endpoint")
        );
        assert_eq!(history[1].subagent_item_id, Some(item));
        assert_eq!(
            history[1].subagent_model.as_deref(),
            Some("claude-quick-test")
        );
        assert!(!history[1].starts_turn);
        assert_eq!(history[2].body, "");
        assert_eq!(history[2].subagent_model, None);
        assert_eq!(history[2].subagent_end, Some(SubagentEnd::Stopped));
        assert_eq!(history[2].subagent_item_id, None);
        assert_eq!(history[3].role, Role::Manager);
        assert!(history[3].starts_turn);
        assert!(!history[4].starts_turn);

        items.remove(item).await.unwrap();
        let history = chat.history("a").await.unwrap();
        assert_eq!(history[1].subagent_item_id, None);
    }

    // The columns for subagents are added to the table as it stands: rebuilding it would
    // delete the images of every message.
    #[tokio::test]
    async fn messages_from_before_subagent_ends_keep_their_images() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut before = sqlx::migrate!();
        let migrations = before.migrations.to_vec();
        let earlier = migrations
            .into_iter()
            .filter(|migration| migration.version < 18);
        before.migrations = std::borrow::Cow::Owned(earlier.collect());
        before.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO chat_sessions (id) VALUES ('s');
             INSERT INTO chat_messages (id, session_id, role, body) VALUES
                 (1, 's', 'user', 'look'), (2, 's', 'manager', 'Seen.'), (3, 's', 'peer', 'Go on.');
             INSERT INTO chat_images (message_id, media_type, data) VALUES (1, 'png', x'00');",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::migrate!().run(&pool).await.unwrap();

        let history = ChatService::new(pool).history("s").await.unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].images.len(), 1);
        assert!(history.iter().all(|message| {
            message.subagent_end.is_none() && message.subagent_id.is_none() && !message.starts_turn
        }));
    }

    #[tokio::test]
    async fn a_subagent_end_from_before_models_has_none() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut before = sqlx::migrate!();
        let migrations = before.migrations.to_vec();
        let earlier = migrations
            .into_iter()
            .filter(|migration| migration.version < 21);
        before.migrations = std::borrow::Cow::Owned(earlier.collect());
        before.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO chat_sessions (id) VALUES ('s');
             INSERT INTO chat_messages (id, session_id, role, body) VALUES (1, 's', 'user', 'look');
             INSERT INTO chat_messages
                 (id, session_id, role, body, subagent_end, subagent_id, subagent_description)
                 VALUES (2, 's', 'peer', 'It is in.', 'finished', 'a1', 'Add the endpoint');
             INSERT INTO chat_images (message_id, media_type, data) VALUES (1, 'png', x'00');",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::migrate!().run(&pool).await.unwrap();

        let history = ChatService::new(pool).history("s").await.unwrap();
        assert_eq!(history[0].images.len(), 1);
        assert_eq!(history[1].subagent_end, Some(SubagentEnd::Finished));
        assert_eq!(history[1].body, "It is in.");
        assert_eq!(history[1].subagent_model, None);
    }

    #[tokio::test]
    async fn a_standalone_chat_is_a_scope_of_its_own() {
        use crate::standalone::{NewStandalone, StandaloneService};

        let (chat, tasks) = services().await;
        let chats = StandaloneService::new(chat.pool.clone());
        // The first task and the first chat share the id 1.
        let export = Scope::Task(task(&tasks, "export").await);
        let new = NewStandalone {
            dir: "/work/spool".to_owned(),
            model: None,
        };
        let standalone = Scope::Standalone(chats.create(new).await.unwrap().id);
        assert_eq!(export.task_id().map(|id| id.0), Some(1));
        assert_eq!(standalone.standalone_id().map(|id| id.0), Some(1));

        chat.start_session(Scope::Root, "root-1").await.unwrap();
        chat.start_session(export, "export-1").await.unwrap();
        assert_eq!(current_id(&chat, standalone).await, None);
        chat.start_session(standalone, "chat-1").await.unwrap();
        chat.start_session(standalone, "chat-2").await.unwrap();
        assert_eq!(
            current_id(&chat, standalone).await.as_deref(),
            Some("chat-2")
        );
        assert_eq!(
            current_id(&chat, Scope::Root).await.as_deref(),
            Some("root-1")
        );
        assert_eq!(current_id(&chat, export).await.as_deref(), Some("export-1"));

        chat.mark_unread("chat-2", Unread::Failed).await.unwrap();
        chat.mark_unread("root-1", Unread::Finished).await.unwrap();
        assert!(!chat.mark_seen(export).await.unwrap());
        assert!(chat.mark_seen(Scope::Root).await.unwrap());
        assert_eq!(chat.unread().await.unwrap(), [(standalone, Unread::Failed)]);
        assert!(chat.mark_seen(standalone).await.unwrap());
        assert_eq!(chat.unread().await.unwrap(), []);

        let quick = ManagerModel {
            chosen: Some("quick".into()),
            reported: Some("claude-quick-test".into()),
            ..ManagerModel::default()
        };
        let default = ManagerModel {
            reported: Some("claude-test-1".into()),
            ..ManagerModel::default()
        };
        chat.save_model(standalone, &default).await.unwrap();
        chat.save_model(standalone, &quick).await.unwrap();
        chat.save_model(export, &default).await.unwrap();
        assert_eq!(chat.model(standalone).await.unwrap(), quick);
        assert_eq!(chat.model(export).await.unwrap(), default);
        assert_eq!(
            chat.model(Scope::Root).await.unwrap(),
            ManagerModel::default()
        );

        let missing = Scope::Standalone(StandaloneId(42));
        assert!(matches!(
            chat.start_session(missing, "x").await,
            Err(Error::ChatNotFound(42))
        ));
        assert!(matches!(
            chat.save_model(missing, &quick).await,
            Err(Error::ChatNotFound(42))
        ));
    }

    #[tokio::test]
    async fn sessions_need_an_existing_task_and_go_with_it() {
        let (chat, tasks) = services().await;
        let missing = chat.start_session(Scope::Task(TaskId(42)), "x").await;
        assert!(matches!(missing, Err(Error::TaskNotFound(_))));

        let export = Scope::Task(task(&tasks, "export").await);
        chat.start_session(export, "export-1").await.unwrap();
        let png = NewImage::new(PNG.to_vec()).unwrap();
        let sent = chat.append_user("export-1", "hello", &[png]).await.unwrap();
        tasks.delete("1").await.unwrap();

        assert!(chat.current_session(export).await.unwrap().is_none());
        assert!(chat.history("export-1").await.unwrap().is_empty());
        assert!(chat.image(sent.images[0]).await.is_err());
    }
}
