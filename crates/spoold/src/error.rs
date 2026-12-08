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
            err @ spool_core::Error::EmptyTitle => {
                (StatusCode::BAD_REQUEST, err.to_string()).into_response()
            }
            spool_core::Error::Database(err) => {
                error!(%err, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
            }
        }
    }
}
