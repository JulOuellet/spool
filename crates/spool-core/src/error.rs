#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("message must not be empty")]
    EmptyMessage,
    #[error("only PNG, JPEG, GIF and WebP images can be attached")]
    UnsupportedImage,
    #[error("an image may be at most 5 MB")]
    ImageTooLarge,
    #[error("a message may carry at most 6 images")]
    TooManyImages,
    #[error("no image has id {0}")]
    ImageNotFound(i64),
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
    #[error("say what is needed from the user")]
    EmptyRequest,
    #[error("no queue item has id {0}")]
    RequestNotFound(i64),
    #[error("the item does not belong to that task")]
    ItemOfAnotherTask,
    #[error("no chat has id {0}")]
    ChatNotFound(i64),
    #[error("the chat {0:?} is closed; reopen it first")]
    ChatClosed(String),
    #[error("a chat needs a folder to run in")]
    EmptyFolder,
    #[error("name must not be empty")]
    EmptyName,
    #[error("database error")]
    Database(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
