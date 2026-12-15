use chrono::{DateTime, Utc};
use sqlx::{SqliteConnection, SqlitePool};

use crate::chat::Scope;
use crate::items::{self, ItemId};
use crate::standalone::StandaloneId;
use crate::tasks::{self, TaskId};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct RequestId(pub i64);

/// Who raised a request, and so who is told once the user has handled it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raiser {
    User,
    /// The agent of a chat: a manager, or a standalone chat.
    Manager(Scope),
}

/// One entry of the queue: something that is needed from the user.
#[derive(Debug, Clone)]
pub struct Request {
    pub id: RequestId,
    /// What is needed.
    pub body: String,
    pub raised_by: Raiser,
    /// The task it is about, if any.
    pub task_id: Option<TaskId>,
    /// The item of that task it is about, if any.
    pub item_id: Option<ItemId>,
    /// Its place in the queue, counted from 1.
    pub position: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewRequest {
    pub body: String,
    pub raised_by: Raiser,
    /// The ref or id of the task it is about. Left out, it is the item's task, else the
    /// task of the manager who raises it.
    pub task: Option<String>,
    pub item: Option<ItemId>,
    pub place: Place,
}

/// Where a new request goes in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    End,
    /// A position counted from 1; past the end means the end.
    At(usize),
}

#[derive(Clone)]
pub struct RequestService {
    pool: SqlitePool,
}

impl RequestService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn raise(&self, new: NewRequest) -> Result<Request> {
        let body = new.body.trim();
        if body.is_empty() {
            return Err(Error::EmptyRequest);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let named_task = match &new.task {
            Some(selector) => Some(tasks::require_id(&mut tx, selector).await?),
            None => None,
        };
        let item_task = match new.item {
            Some(item) => items::require(&mut tx, item).await?.task_id,
            None => None,
        };
        if new.item.is_some() && named_task.is_some_and(|task| item_task != Some(task)) {
            return Err(Error::ItemOfAnotherTask);
        }
        let (manager_task, standalone) = match new.raised_by {
            Raiser::Manager(scope) => (scope.task_id(), scope.standalone_id()),
            Raiser::User => (None, None),
        };
        let row = NewRow {
            body,
            raised_by: RaisedBy::of(new.raised_by),
            manager_task_id: manager_task,
            standalone_id: standalone,
            task_id: named_task.or(item_task).or(manager_task),
            item_id: new.item,
        };

        let mut ids = ids_in_order(&mut tx).await?;
        let id = insert(&mut tx, &row).await.map_err(|err| match &err {
            // The item and the named task were found above, which leaves who raised it.
            sqlx::Error::Database(db) if db.is_foreign_key_violation() => match standalone {
                Some(chat) => Error::ChatNotFound(chat.0),
                None => Error::TaskNotFound(
                    manager_task.map_or_else(String::new, |id| id.0.to_string()),
                ),
            },
            _ => err.into(),
        })?;
        let index = match new.place {
            Place::End => ids.len(),
            Place::At(position) => index_for(position, ids.len()),
        };
        ids.insert(index, id);
        renumber(&mut tx, &ids).await?;
        let request = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(request)
    }

    /// The queue, first to last.
    pub async fn list(&self) -> Result<Vec<Request>> {
        let mut conn = self.pool.acquire().await?;
        let rows = select_all(&mut conn).await?;
        Ok(rows.into_iter().map(Request::from).collect())
    }

    /// Takes a request out of the queue, because the user handled it or because whoever
    /// raised it took it back. Returns it as it was, which tells who raised it.
    pub async fn close(&self, id: RequestId) -> Result<Request> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let request = require(&mut tx, id).await?;
        delete(&mut tx, id).await?;
        tx.commit().await?;
        Ok(request)
    }

    /// Moves a request to `position`, counted from 1.
    pub async fn move_to(&self, id: RequestId, position: usize) -> Result<Request> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut ids = ids_in_order(&mut tx).await?;
        let Some(current) = ids.iter().position(|other| *other == id) else {
            return Err(Error::RequestNotFound(id.0));
        };
        ids.remove(current);
        ids.insert(index_for(position, ids.len()), id);
        renumber(&mut tx, &ids).await?;
        let request = require(&mut tx, id).await?;
        tx.commit().await?;
        Ok(request)
    }
}

// Turns a position counted from 1 into an index in a queue of `len` requests.
fn index_for(position: usize, len: usize) -> usize {
    position.saturating_sub(1).min(len)
}

// Must match the CHECK constraint on requests.raised_by.
#[derive(Debug, Clone, Copy, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
enum RaisedBy {
    User,
    RootManager,
    TaskManager,
    StandaloneChat,
}

impl RaisedBy {
    fn of(raiser: Raiser) -> Self {
        match raiser {
            Raiser::User => Self::User,
            Raiser::Manager(Scope::Root) => Self::RootManager,
            Raiser::Manager(Scope::Task(_)) => Self::TaskManager,
            Raiser::Manager(Scope::Standalone(_)) => Self::StandaloneChat,
        }
    }
}

// A request as the table holds it: who raised it takes three columns.
#[derive(sqlx::FromRow)]
struct Row {
    id: RequestId,
    body: String,
    raised_by: RaisedBy,
    manager_task_id: Option<TaskId>,
    standalone_id: Option<StandaloneId>,
    task_id: Option<TaskId>,
    item_id: Option<ItemId>,
    position: i64,
    created_at: DateTime<Utc>,
}

impl From<Row> for Request {
    fn from(row: Row) -> Self {
        let raised_by = match (row.raised_by, row.manager_task_id, row.standalone_id) {
            (RaisedBy::User, ..) => Raiser::User,
            (RaisedBy::TaskManager, Some(task), _) => Raiser::Manager(Scope::Task(task)),
            (RaisedBy::StandaloneChat, _, Some(chat)) => Raiser::Manager(Scope::Standalone(chat)),
            // The table's CHECKs rule out a task's manager without a task, and a
            // standalone chat without a chat.
            (RaisedBy::RootManager | RaisedBy::TaskManager | RaisedBy::StandaloneChat, ..) => {
                Raiser::Manager(Scope::Root)
            }
        };
        Self {
            id: row.id,
            body: row.body,
            raised_by,
            task_id: row.task_id,
            item_id: row.item_id,
            position: row.position,
            created_at: row.created_at,
        }
    }
}

struct NewRow<'a> {
    body: &'a str,
    raised_by: RaisedBy,
    manager_task_id: Option<TaskId>,
    standalone_id: Option<StandaloneId>,
    task_id: Option<TaskId>,
    item_id: Option<ItemId>,
}

// The stored positions only order the rows, and deleting a task or a request leaves gaps
// in them, so the place in the queue is counted when reading.
async fn require(conn: &mut SqliteConnection, id: RequestId) -> Result<Request> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT * FROM ( \
             SELECT id, body, raised_by, manager_task_id, standalone_id, task_id, item_id, \
             created_at, \
             row_number() OVER (ORDER BY position, id) AS position FROM requests \
         ) WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.map(Request::from).ok_or(Error::RequestNotFound(id.0))
}

async fn select_all(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(
        "SELECT id, body, raised_by, manager_task_id, standalone_id, task_id, item_id, \
         created_at, \
         row_number() OVER (ORDER BY position, id) AS position FROM requests \
         ORDER BY position",
    )
    .fetch_all(conn)
    .await
}

async fn ids_in_order(conn: &mut SqliteConnection) -> sqlx::Result<Vec<RequestId>> {
    sqlx::query_scalar("SELECT id FROM requests ORDER BY position, id")
        .fetch_all(conn)
        .await
}

async fn insert(conn: &mut SqliteConnection, row: &NewRow<'_>) -> sqlx::Result<RequestId> {
    sqlx::query_scalar(
        "INSERT INTO requests \
         (body, raised_by, manager_task_id, standalone_id, task_id, item_id, position) \
         VALUES (?, ?, ?, ?, ?, ?, 0) RETURNING id",
    )
    .bind(row.body)
    .bind(row.raised_by)
    .bind(row.manager_task_id)
    .bind(row.standalone_id)
    .bind(row.task_id)
    .bind(row.item_id)
    .fetch_one(conn)
    .await
}

// Rewrites positions as 1, 2, 3... in the given order.
async fn renumber(conn: &mut SqliteConnection, ids: &[RequestId]) -> sqlx::Result<()> {
    for (index, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE requests SET position = ? WHERE id = ?")
            .bind(index as i64 + 1)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn delete(conn: &mut SqliteConnection, id: RequestId) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM requests WHERE id = ?")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;
    use crate::items::{ItemService, NewItem};
    use crate::tasks::{NewTask, TaskService};

    struct Board {
        requests: RequestService,
        items: ItemService,
        tasks: TaskService,
    }

    async fn board() -> Board {
        let pool = crate::db::test_pool().await;
        Board {
            requests: RequestService::new(pool.clone()),
            items: ItemService::new(pool.clone()),
            tasks: TaskService::new(pool),
        }
    }

    impl Board {
        async fn task(&self, reference: &str) -> TaskId {
            let new = NewTask {
                title: "task".to_owned(),
                reference: Some(reference.to_owned()),
                ..NewTask::default()
            };
            let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
            self.tasks.create(new, today).await.unwrap().id
        }

        async fn item(&self, title: &str, task: &str) -> ItemId {
            let new = NewItem {
                title: title.to_owned(),
                task: task.to_owned(),
            };
            self.items.create(new).await.unwrap().id
        }

        async fn raise(&self, new: NewRequest) -> Request {
            self.requests.raise(new).await.unwrap()
        }

        // Also checks that the positions count from 1 without gaps.
        async fn bodies(&self) -> Vec<String> {
            let queue = self.requests.list().await.unwrap();
            let positions: Vec<i64> = queue.iter().map(|request| request.position).collect();
            let expected: Vec<i64> = (1..=queue.len() as i64).collect();
            assert_eq!(positions, expected);
            queue.into_iter().map(|request| request.body).collect()
        }
    }

    fn by_user(body: &str) -> NewRequest {
        NewRequest {
            body: body.to_owned(),
            raised_by: Raiser::User,
            task: None,
            item: None,
            place: Place::End,
        }
    }

    fn by_manager(body: &str, scope: Scope) -> NewRequest {
        NewRequest {
            raised_by: Raiser::Manager(scope),
            ..by_user(body)
        }
    }

    #[tokio::test]
    async fn the_users_own_request_is_text_only() {
        let board = board().await;

        let request = board.raise(by_user("  call the bank  ")).await;

        assert_eq!(request.body, "call the bank");
        assert_eq!(request.raised_by, Raiser::User);
        assert_eq!((request.task_id, request.item_id), (None, None));
        assert_eq!(request.position, 1);
        assert!(matches!(
            board.requests.raise(by_user("  ")).await,
            Err(Error::EmptyRequest)
        ));
    }

    #[tokio::test]
    async fn a_request_is_about_the_named_task_else_the_items_else_the_managers() {
        let board = board().await;
        let data = board.task("DATA-1").await;
        let plat = board.task("PLAT-2").await;
        let build = board.item("build", "DATA-1").await;
        let manager = Scope::Task(plat);

        let about_item = board
            .raise(NewRequest {
                item: Some(build),
                ..by_manager("merge PR #12", manager)
            })
            .await;
        let about_named = board
            .raise(NewRequest {
                task: Some("DATA-1".to_owned()),
                ..by_manager("which schema?", Scope::Root)
            })
            .await;
        let about_own = board.raise(by_manager("review the plan", manager)).await;
        let about_nothing = board.raise(by_manager("anything?", Scope::Root)).await;

        assert_eq!(about_item.task_id, Some(data));
        assert_eq!(about_item.item_id, Some(build));
        assert_eq!(about_item.raised_by, Raiser::Manager(manager));
        assert_eq!(about_named.task_id, Some(data));
        assert_eq!(about_named.raised_by, Raiser::Manager(Scope::Root));
        assert_eq!(about_own.task_id, Some(plat));
        assert_eq!(about_nothing.task_id, None);
    }

    #[tokio::test]
    async fn an_item_can_have_several_requests() {
        let board = board().await;
        board.task("DATA-1").await;
        let build = board.item("build", "DATA-1").await;

        for body in ["merge PR #12", "keep the old endpoint?"] {
            let new = NewRequest {
                item: Some(build),
                ..by_user(body)
            };
            board.raise(new).await;
        }

        let queue = board.requests.list().await.unwrap();
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|request| request.item_id == Some(build)));
    }

    #[tokio::test]
    async fn raise_refuses_what_does_not_exist_or_does_not_go_together() {
        let board = board().await;
        board.task("DATA-1").await;
        board.task("PLAT-2").await;
        let build = board.item("build", "DATA-1").await;

        let unknown_item = NewRequest {
            item: Some(ItemId(99)),
            ..by_user("x")
        };
        let unknown_task = NewRequest {
            task: Some("NOPE".to_owned()),
            ..by_user("x")
        };
        let other_task = NewRequest {
            item: Some(build),
            task: Some("PLAT-2".to_owned()),
            ..by_user("x")
        };
        let unknown_manager = by_manager("x", Scope::Task(TaskId(99)));
        let unknown_chat = by_manager("x", Scope::Standalone(StandaloneId(99)));

        let raise = |new| board.requests.raise(new);
        assert!(matches!(
            raise(unknown_item).await,
            Err(Error::ItemNotFound(99))
        ));
        assert!(matches!(
            raise(unknown_task).await,
            Err(Error::TaskNotFound(_))
        ));
        assert!(matches!(
            raise(other_task).await,
            Err(Error::ItemOfAnotherTask)
        ));
        assert!(matches!(
            raise(unknown_manager).await,
            Err(Error::TaskNotFound(task)) if task == "99"
        ));
        assert!(matches!(
            raise(unknown_chat).await,
            Err(Error::ChatNotFound(99))
        ));
        assert!(board.bodies().await.is_empty());
    }

    #[tokio::test]
    async fn a_standalone_chat_raises_requests_about_no_task_unless_it_names_one() {
        let board = board().await;
        let data = board.task("DATA-1").await;
        let new = crate::standalone::NewStandalone {
            dir: "/work/spool".to_owned(),
            model: None,
        };
        let chats = crate::standalone::StandaloneService::new(board.requests.pool.clone());
        let chat = Scope::Standalone(chats.create(new).await.unwrap().id);

        let plain = board.raise(by_manager("which branch?", chat)).await;
        let about = board
            .raise(NewRequest {
                task: Some("DATA-1".to_owned()),
                ..by_manager("is DATA-1 still wanted?", chat)
            })
            .await;

        assert_eq!(plain.raised_by, Raiser::Manager(chat));
        assert_eq!(plain.task_id, None);
        assert_eq!(about.task_id, Some(data));
        let closed = board.requests.close(plain.id).await.unwrap();
        assert_eq!(closed.raised_by, Raiser::Manager(chat));
        let queue = board.requests.list().await.unwrap();
        assert_eq!(queue[0].raised_by, Raiser::Manager(chat));
    }

    #[tokio::test]
    async fn a_request_goes_to_the_end_the_front_or_a_position() {
        let board = board().await;
        board.raise(by_user("first")).await;
        board.raise(by_user("second")).await;

        let front = NewRequest {
            place: Place::At(1),
            ..by_user("front")
        };
        let middle = NewRequest {
            place: Place::At(3),
            ..by_user("middle")
        };
        let far = NewRequest {
            place: Place::At(99),
            ..by_user("far")
        };

        assert_eq!(board.raise(front).await.position, 1);
        assert_eq!(board.raise(middle).await.position, 3);
        assert_eq!(board.raise(far).await.position, 5);
        assert_eq!(
            board.bodies().await,
            ["front", "first", "middle", "second", "far"]
        );
    }

    #[tokio::test]
    async fn close_takes_the_request_out_and_returns_it() {
        let board = board().await;
        let task = board.task("DATA-1").await;
        let first = board.raise(by_user("first")).await;
        let asked = board
            .raise(by_manager("which schema?", Scope::Task(task)))
            .await;
        board.raise(by_user("last")).await;

        let closed = board.requests.close(asked.id).await.unwrap();
        let again = board.requests.close(asked.id).await;

        assert_eq!(closed.body, "which schema?");
        assert_eq!(closed.raised_by, Raiser::Manager(Scope::Task(task)));
        assert!(matches!(again, Err(Error::RequestNotFound(id)) if id == asked.id.0));
        assert_eq!(board.bodies().await, ["first", "last"]);

        board.requests.close(first.id).await.unwrap();
        assert_eq!(board.bodies().await, ["last"]);
    }

    #[tokio::test]
    async fn move_to_reorders() {
        let board = board().await;
        let mut ids = Vec::new();
        for body in ["one", "two", "three"] {
            ids.push(board.raise(by_user(body)).await.id);
        }

        board.requests.move_to(ids[2], 1).await.unwrap();
        assert_eq!(board.bodies().await, ["three", "one", "two"]);

        let moved = board.requests.move_to(ids[2], 2).await.unwrap();
        assert_eq!(moved.position, 2);
        assert_eq!(board.bodies().await, ["one", "three", "two"]);

        board.requests.move_to(ids[0], 99).await.unwrap();
        assert_eq!(board.bodies().await, ["three", "two", "one"]);

        let unknown = board.requests.move_to(RequestId(99), 1).await;
        assert!(matches!(unknown, Err(Error::RequestNotFound(99))));
    }

    #[tokio::test]
    async fn deleting_a_task_deletes_the_requests_about_it_and_of_its_manager() {
        let board = board().await;
        let data = board.task("DATA-1").await;
        board.task("PLAT-2").await;
        let about = |task: &str, new: NewRequest| NewRequest {
            task: Some(task.to_owned()),
            ..new
        };
        board.raise(by_user("mine")).await;
        board
            .raise(by_manager("DATA-1 asks", Scope::Task(data)))
            .await;
        let across = by_manager("DATA-1 asks about PLAT-2", Scope::Task(data));
        board.raise(about("PLAT-2", across)).await;
        let from_root = by_manager("root asks about DATA-1", Scope::Root);
        board.raise(about("DATA-1", from_root)).await;
        board.raise(about("PLAT-2", by_user("about PLAT-2"))).await;

        board.tasks.delete("DATA-1").await.unwrap();

        assert_eq!(board.bodies().await, ["mine", "about PLAT-2"]);
    }

    #[tokio::test]
    async fn deleting_an_item_keeps_its_requests_without_the_item() {
        let board = board().await;
        let task = board.task("DATA-1").await;
        let build = board.item("build", "DATA-1").await;
        let new = NewRequest {
            item: Some(build),
            ..by_manager("merge PR #12", Scope::Task(task))
        };
        board.raise(new).await;

        board.items.remove(build).await.unwrap();

        let queue = board.requests.list().await.unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].item_id, None);
        assert_eq!(queue[0].task_id, Some(task));
    }

    #[tokio::test]
    async fn finishing_an_item_leaves_its_requests_in_the_queue() {
        let board = board().await;
        board.task("DATA-1").await;
        let build = board.item("build", "DATA-1").await;
        let new = NewRequest {
            item: Some(build),
            ..by_user("merge PR #12")
        };
        board.raise(new).await;

        let done = crate::items::Status::Done;
        board.items.set_status(build, done).await.unwrap();

        assert_eq!(board.bodies().await, ["merge PR #12"]);
    }

    // What the queue held before requests existed becomes the user's own requests.
    #[tokio::test]
    async fn queued_items_become_requests_of_the_user() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut before = sqlx::migrate!();
        let migrations = before.migrations.to_vec();
        let earlier = migrations
            .into_iter()
            .filter(|migration| migration.version < 14);
        before.migrations = Cow::Owned(earlier.collect());
        before.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO tasks (id, title, start_date) VALUES (1, 'task', '2026-12-01');
             INSERT INTO items (id, title, task_id) VALUES
                 (1, 'design', 1), (2, 'build', 1), (3, 'call the bank', NULL), (4, 'ship', 1);
             INSERT INTO queue_entries (item_id, position, note) VALUES
                 (3, 1, NULL), (2, 2, 'v1 or v2 schema?'), (1, 3, '  ');
             INSERT INTO chat_sessions (id) VALUES ('s');
             INSERT INTO chat_messages (id, session_id, role, body) VALUES (1, 's', 'user', 'hi');
             INSERT INTO chat_images (message_id, media_type, data) VALUES (1, 'png', x'00');",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::migrate!().run(&pool).await.unwrap();

        let queue = RequestService::new(pool.clone()).list().await.unwrap();
        let summary: Vec<_> = queue
            .iter()
            .map(|request| (request.body.as_str(), request.task_id, request.item_id))
            .collect();
        assert_eq!(
            summary,
            [
                ("call the bank", None, None),
                ("v1 or v2 schema?", Some(TaskId(1)), Some(ItemId(2))),
                ("design", Some(TaskId(1)), Some(ItemId(1))),
            ]
        );
        assert!(
            queue
                .iter()
                .all(|request| request.raised_by == Raiser::User)
        );
        let kept: (i64, i64, bool) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM items), (SELECT count(*) FROM chat_images), \
             (SELECT from_queue FROM chat_messages)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(kept, (4, 1, false));
    }
}
