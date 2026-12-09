#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("message must not be empty")]
    EmptyMessage,
    #[error("title must not be empty")]
    EmptyTitle,
    #[error("due date is before start date")]
    DueBeforeStart,
    #[error("ref {0:?} is already used by another task")]
    DuplicateRef(String),
    #[error("no task matches {0:?}")]
    TaskNotFound(String),
    #[error("no item has id {0}")]
    ItemNotFound(i64),
    #[error("an item cannot depend on itself")]
    SelfDependency,
    #[error("items can only depend on items of the same task")]
    DependencyAcrossTasks,
    #[error("that dependency would create a loop")]
    DependencyCycle,
    #[error("item {0} is not in the queue")]
    NotQueued(i64),
    #[error("database error")]
    Database(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
