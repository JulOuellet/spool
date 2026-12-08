#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("title must not be empty")]
    EmptyTitle,
    #[error("database error")]
    Database(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
