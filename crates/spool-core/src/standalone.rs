use std::path::Path;

use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::chat::{self, ManagerModel, Scope};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct StandaloneId(pub i64);

/// A chat that belongs to no task: Claude Code running in a folder the user chose.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct StandaloneChat {
    pub id: StandaloneId,
    pub name: String,
    /// The folder its Claude Code runs in, an absolute path. Core only stores it.
    pub dir: String,
    pub created_at: DateTime<Utc>,
    /// Set while the chat is closed: it is kept, but shown nowhere and runs nothing.
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct NewStandalone {
    pub dir: String,
    /// The model the user chose for it, such as `opus`; `None` leaves it to Claude Code.
    pub model: Option<String>,
}

#[derive(Clone)]
pub struct StandaloneService {
    pool: SqlitePool,
}

impl StandaloneService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Creates a chat named after its folder, with a number when another chat, open or
    /// closed, has that name already.
    pub async fn create(&self, new: NewStandalone) -> Result<StandaloneChat> {
        let dir = new.dir.trim();
        if dir.is_empty() {
            return Err(Error::EmptyFolder);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let taken = names(&mut tx).await?;
        let name = free_name(&name_of(dir), &taken);
        let created = insert(&mut tx, &name, dir).await?;
        let chosen = new.model.filter(|model| !model.trim().is_empty());
        if chosen.is_some() {
            let model = ManagerModel {
                chosen,
                ..ManagerModel::default()
            };
            chat::upsert_model(&mut tx, Scope::Standalone(created.id), &model).await?;
        }
        tx.commit().await?;
        Ok(created)
    }

    /// Every chat, open or closed, oldest first.
    pub async fn list(&self) -> Result<Vec<StandaloneChat>> {
        let mut conn = self.pool.acquire().await?;
        Ok(select_all(&mut conn).await?)
    }

    pub async fn find(&self, id: StandaloneId) -> Result<StandaloneChat> {
        let mut conn = self.pool.acquire().await?;
        select(&mut conn, id)
            .await?
            .ok_or(Error::ChatNotFound(id.0))
    }

    /// The chat, unless it is closed: a closed one is not talked to and runs nothing.
    pub async fn find_open(&self, id: StandaloneId) -> Result<StandaloneChat> {
        let found = self.find(id).await?;
        if found.closed_at.is_some() {
            return Err(Error::ChatClosed(found.name));
        }
        Ok(found)
    }

    pub async fn rename(&self, id: StandaloneId, name: &str) -> Result<StandaloneChat> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        let mut conn = self.pool.acquire().await?;
        update_name(&mut conn, id, name)
            .await?
            .ok_or(Error::ChatNotFound(id.0))
    }

    /// Closes the chat, or reopens it. A closed chat keeps its conversation.
    pub async fn set_closed(&self, id: StandaloneId, closed: bool) -> Result<StandaloneChat> {
        let mut conn = self.pool.acquire().await?;
        update_closed(&mut conn, id, closed)
            .await?
            .ok_or(Error::ChatNotFound(id.0))
    }

    /// Deletes the chat for good, with its conversations, its model and what it asked for
    /// in the queue.
    pub async fn delete(&self, id: StandaloneId) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        if delete(&mut conn, id).await? {
            Ok(())
        } else {
            Err(Error::ChatNotFound(id.0))
        }
    }
}

// The last component of the folder's path; the path itself when it has none, as `/`.
fn name_of(dir: &str) -> String {
    match Path::new(dir).file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => dir.to_owned(),
    }
}

// `base`, else the first of `base 2`, `base 3`... that is not taken.
fn free_name(base: &str, taken: &[String]) -> String {
    let numbered = (2..).map(|number| format!("{base} {number}"));
    std::iter::once(base.to_owned())
        .chain(numbered)
        .find(|name| !taken.contains(name))
        .expect("the numbers do not run out")
}

async fn names(conn: &mut SqliteConnection) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT name FROM standalone_chats")
        .fetch_all(conn)
        .await
}

async fn insert(
    conn: &mut SqliteConnection,
    name: &str,
    dir: &str,
) -> sqlx::Result<StandaloneChat> {
    sqlx::query_as("INSERT INTO standalone_chats (name, dir) VALUES (?, ?) RETURNING *")
        .bind(name)
        .bind(dir)
        .fetch_one(conn)
        .await
}

async fn select_all(conn: &mut SqliteConnection) -> sqlx::Result<Vec<StandaloneChat>> {
    sqlx::query_as("SELECT * FROM standalone_chats ORDER BY id")
        .fetch_all(conn)
        .await
}

async fn select(
    conn: &mut SqliteConnection,
    id: StandaloneId,
) -> sqlx::Result<Option<StandaloneChat>> {
    sqlx::query_as("SELECT * FROM standalone_chats WHERE id = ?")
        .bind(id)
        .fetch_optional(conn)
        .await
}

async fn update_name(
    conn: &mut SqliteConnection,
    id: StandaloneId,
    name: &str,
) -> sqlx::Result<Option<StandaloneChat>> {
    sqlx::query_as("UPDATE standalone_chats SET name = ? WHERE id = ? RETURNING *")
        .bind(name)
        .bind(id)
        .fetch_optional(conn)
        .await
}

async fn update_closed(
    conn: &mut SqliteConnection,
    id: StandaloneId,
    closed: bool,
) -> sqlx::Result<Option<StandaloneChat>> {
    sqlx::query_as(
        "UPDATE standalone_chats \
         SET closed_at = CASE WHEN ? THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now') END \
         WHERE id = ? RETURNING *",
    )
    .bind(closed)
    .bind(id)
    .fetch_optional(conn)
    .await
}

async fn delete(conn: &mut SqliteConnection, id: StandaloneId) -> sqlx::Result<bool> {
    let deleted = sqlx::query("DELETE FROM standalone_chats WHERE id = ?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(deleted.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;
    use crate::chat::{ChatService, NewImage, Role, Unread};
    use crate::requests::{NewRequest, Place, Raiser, RequestService};
    use crate::tasks::TaskId;

    struct Rig {
        chats: StandaloneService,
        chat: ChatService,
        requests: RequestService,
    }

    async fn rig() -> Rig {
        let pool = crate::db::test_pool().await;
        Rig {
            chats: StandaloneService::new(pool.clone()),
            chat: ChatService::new(pool.clone()),
            requests: RequestService::new(pool),
        }
    }

    fn in_dir(dir: &str) -> NewStandalone {
        NewStandalone {
            dir: dir.to_owned(),
            model: None,
        }
    }

    impl Rig {
        async fn create(&self, dir: &str) -> StandaloneChat {
            self.chats.create(in_dir(dir)).await.unwrap()
        }

        async fn ask(&self, body: &str, by: StandaloneId) {
            let new = NewRequest {
                body: body.to_owned(),
                raised_by: Raiser::Manager(Scope::Standalone(by)),
                task: None,
                item: None,
                place: Place::End,
            };
            self.requests.raise(new).await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_chat_is_named_after_its_folder_with_a_number_when_the_name_is_taken() {
        let rig = rig().await;

        let first = rig.create("  /work/spool  ").await;
        let second = rig.create("/elsewhere/spool/").await;
        rig.chats.set_closed(second.id, true).await.unwrap();
        let third = rig.create("/work/spool").await;
        let root = rig.create("/").await;

        assert_eq!(first.dir, "/work/spool");
        assert_eq!(first.closed_at, None);
        let names = [first.name, second.name, third.name, root.name];
        assert_eq!(names, ["spool", "spool 2", "spool 3", "/"]);
        assert!(matches!(
            rig.chats.create(in_dir("  ")).await,
            Err(Error::EmptyFolder)
        ));
    }

    #[tokio::test]
    async fn a_chat_is_created_with_the_model_chosen_for_it() {
        let rig = rig().await;

        let plain = rig.create("/work/spool").await;
        let chosen = NewStandalone {
            model: Some("quick".to_owned()),
            ..in_dir("/work/api")
        };
        let quick = rig.chats.create(chosen).await.unwrap();

        let model = |id| rig.chat.model(Scope::Standalone(id));
        assert_eq!(model(plain.id).await.unwrap(), ManagerModel::default());
        assert_eq!(
            model(quick.id).await.unwrap().chosen.as_deref(),
            Some("quick")
        );
        assert_eq!(
            rig.chat.model(Scope::Root).await.unwrap(),
            ManagerModel::default()
        );
    }

    #[tokio::test]
    async fn a_chat_can_be_renamed() {
        let rig = rig().await;
        let created = rig.create("/work/spool").await;

        let renamed = rig.chats.rename(created.id, "  the queue bug ").await;
        let empty = rig.chats.rename(created.id, " ").await;
        let unknown = rig.chats.rename(StandaloneId(99), "x").await;

        assert_eq!(renamed.unwrap().name, "the queue bug");
        assert!(matches!(empty, Err(Error::EmptyName)));
        assert!(matches!(unknown, Err(Error::ChatNotFound(99))));
        assert_eq!(
            rig.chats.find(created.id).await.unwrap().name,
            "the queue bug"
        );
    }

    #[tokio::test]
    async fn a_closed_chat_is_kept_and_can_be_reopened() {
        let rig = rig().await;
        let created = rig.create("/work/spool").await;
        let scope = Scope::Standalone(created.id);
        rig.chat.start_session(scope, "s").await.unwrap();
        rig.chat.append("s", Role::User, "hello").await.unwrap();

        let closed = rig.chats.set_closed(created.id, true).await.unwrap();
        assert!(closed.closed_at.is_some());
        assert_eq!(
            rig.chats.list().await.unwrap(),
            std::slice::from_ref(&closed)
        );
        assert_eq!(rig.chats.find(created.id).await.unwrap(), closed);
        assert!(matches!(
            rig.chats.find_open(created.id).await,
            Err(Error::ChatClosed(name)) if name == "spool"
        ));

        let reopened = rig.chats.set_closed(created.id, false).await.unwrap();
        assert_eq!(reopened, created);
        assert_eq!(rig.chats.find_open(created.id).await.unwrap(), created);
        assert_eq!(rig.chat.history("s").await.unwrap().len(), 1);
        assert!(matches!(
            rig.chats.set_closed(StandaloneId(99), true).await,
            Err(Error::ChatNotFound(99))
        ));
    }

    #[tokio::test]
    async fn a_closed_chat_has_nothing_unread() {
        let rig = rig().await;
        let created = rig.create("/work/spool").await;
        let scope = Scope::Standalone(created.id);
        rig.chat.start_session(scope, "s").await.unwrap();
        rig.chat.mark_unread("s", Unread::Finished).await.unwrap();
        assert_eq!(
            rig.chat.unread().await.unwrap(),
            [(scope, Unread::Finished)]
        );

        rig.chats.set_closed(created.id, true).await.unwrap();
        assert_eq!(rig.chat.unread().await.unwrap(), []);

        rig.chats.set_closed(created.id, false).await.unwrap();
        assert_eq!(
            rig.chat.unread().await.unwrap(),
            [(scope, Unread::Finished)]
        );
    }

    #[tokio::test]
    async fn deleting_a_chat_deletes_all_that_was_its_own() {
        let rig = rig().await;
        let kept = rig.create("/work/api").await;
        let chosen = NewStandalone {
            model: Some("quick".to_owned()),
            ..in_dir("/work/spool")
        };
        let gone = rig.chats.create(chosen).await.unwrap();
        let scope = Scope::Standalone(gone.id);
        rig.chat.start_session(scope, "gone-1").await.unwrap();
        rig.chat.start_session(Scope::Root, "root-1").await.unwrap();
        let png = NewImage::new(b"\x89PNG\r\n\x1a\n".to_vec()).unwrap();
        let sent = rig
            .chat
            .append_user("gone-1", "look", &[png])
            .await
            .unwrap();
        rig.ask("which schema?", gone.id).await;
        rig.ask("merge PR #12", kept.id).await;

        rig.chats.delete(gone.id).await.unwrap();

        assert_eq!(rig.chats.list().await.unwrap(), [kept]);
        assert!(rig.chat.current_session(scope).await.unwrap().is_none());
        assert!(rig.chat.history("gone-1").await.unwrap().is_empty());
        assert!(rig.chat.image(sent.images[0]).await.is_err());
        assert_eq!(
            rig.chat.model(scope).await.unwrap(),
            ManagerModel::default()
        );
        let queue = rig.requests.list().await.unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].body, "merge PR #12");
        assert!(
            rig.chat
                .current_session(Scope::Root)
                .await
                .unwrap()
                .is_some()
        );
        assert!(matches!(
            rig.chats.delete(gone.id).await,
            Err(Error::ChatNotFound(_))
        ));
    }

    // A database from before standalone chats keeps what it held.
    #[tokio::test]
    async fn what_was_stored_before_standalone_chats_is_kept() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut before = sqlx::migrate!();
        let migrations = before.migrations.to_vec();
        let earlier = migrations
            .into_iter()
            .filter(|migration| migration.version < 20);
        before.migrations = Cow::Owned(earlier.collect());
        before.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO tasks (id, title, start_date) VALUES (1, 'task', '2026-12-01');
             INSERT INTO items (id, title, task_id) VALUES (1, 'build', 1);
             INSERT INTO chat_sessions (id, task_id, unread) VALUES
                 ('root-1', NULL, 'finished'), ('task-1', 1, 'failed');
             INSERT INTO chat_messages (id, session_id, role, body) VALUES
                 (1, 'root-1', 'user', 'hi'), (2, 'task-1', 'user', 'look');
             INSERT INTO chat_images (message_id, media_type, data) VALUES (2, 'png', x'00');
             INSERT INTO manager_models (task_id, chosen, reported) VALUES
                 (NULL, NULL, 'claude-test-1'), (1, 'quick', 'claude-quick-test');
             INSERT INTO requests (id, body, raised_by, manager_task_id, task_id, item_id, position)
             VALUES
                 (3, 'call the bank', 'user', NULL, NULL, NULL, 2),
                 (5, 'which schema?', 'task_manager', 1, 1, 1, 1),
                 (6, 'anything?', 'root_manager', NULL, NULL, NULL, 7);",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::migrate!().run(&pool).await.unwrap();

        let chat = ChatService::new(pool.clone());
        let task = Scope::Task(TaskId(1));
        assert_eq!(chat_id(&chat, Scope::Root).await, "root-1");
        assert_eq!(chat_id(&chat, task).await, "task-1");
        let history = chat.history("task-1").await.unwrap();
        assert_eq!(history[0].images.len(), 1);
        let mut unread = chat.unread().await.unwrap();
        unread.sort_by_key(|(scope, _)| scope.task_id().map(|id| id.0));
        assert_eq!(
            unread,
            [(Scope::Root, Unread::Finished), (task, Unread::Failed)]
        );
        let root_model = chat.model(Scope::Root).await.unwrap();
        assert_eq!(root_model.reported.as_deref(), Some("claude-test-1"));
        let task_model = chat.model(task).await.unwrap();
        assert_eq!(task_model.chosen.as_deref(), Some("quick"));
        // Each still has one row: saving again replaces it.
        chat.save_model(Scope::Root, &task_model).await.unwrap();
        chat.save_model(task, &root_model).await.unwrap();
        assert_eq!(chat.model(Scope::Root).await.unwrap(), task_model);
        assert_eq!(chat.model(task).await.unwrap(), root_model);

        let queue = RequestService::new(pool.clone()).list().await.unwrap();
        let summary: Vec<_> = queue
            .iter()
            .map(|request| (request.id.0, request.body.as_str(), request.raised_by))
            .collect();
        assert_eq!(
            summary,
            [
                (5, "which schema?", Raiser::Manager(task)),
                (3, "call the bank", Raiser::User),
                (6, "anything?", Raiser::Manager(Scope::Root)),
            ]
        );
        assert_eq!(queue[0].item_id.map(|id| id.0), Some(1));

        // And the new kind of chat lives next to them.
        let chats = StandaloneService::new(pool);
        let created = chats.create(in_dir("/work/spool")).await.unwrap();
        let scope = Scope::Standalone(created.id);
        chat.start_session(scope, "chat-1").await.unwrap();
        chat.save_model(scope, &task_model).await.unwrap();
        assert_eq!(chat_id(&chat, scope).await, "chat-1");
        assert_eq!(chat_id(&chat, Scope::Root).await, "root-1");
        assert_eq!(chat.model(Scope::Root).await.unwrap(), task_model);
    }

    async fn chat_id(chat: &ChatService, scope: Scope) -> String {
        chat.current_session(scope).await.unwrap().unwrap().id
    }
}
