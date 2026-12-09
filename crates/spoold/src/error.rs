use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;

pub struct ApiError(spool_core::Error);

impl From<spool_core::Error> for ApiError {
    fn from(err: spool_core::Error) -> Self {
        Self(err)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self.0 {
            err @ (spool_core::Error::EmptyMessage
            | spool_core::Error::EmptyTitle
            | spool_core::Error::DueBeforeStart
            | spool_core::Error::SelfDependency
            | spool_core::Error::DependencyAcrossTasks
            | spool_core::Error::DependencyCycle
            | spool_core::Error::NotQueued(_)) => {
                (StatusCode::BAD_REQUEST, err.to_string()).into_response()
            }
            err @ spool_core::Error::DuplicateRef(_) => {
                (StatusCode::CONFLICT, err.to_string()).into_response()
            }
            err @ (spool_core::Error::TaskNotFound(_) | spool_core::Error::ItemNotFound(_)) => {
                (StatusCode::NOT_FOUND, err.to_string()).into_response()
            }
            spool_core::Error::Database(err) => {
                error!(%err, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
            }
        }
    }
}
