use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::error;

use crate::manager::Refusal;

pub enum ApiError {
    Core(spool_core::Error),
    /// A manager turned the request down.
    Refused(Refusal),
    BadRequest(String),
    Forbidden(&'static str),
    /// Something on this machine did not work, such as starting a shell.
    Failed(String),
}

impl From<spool_core::Error> for ApiError {
    fn from(err: spool_core::Error) -> Self {
        Self::Core(err)
    }
}

impl From<Refusal> for ApiError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Core(err) => core_response(err),
            Self::Refused(Refusal::EmptyMessage) => {
                (StatusCode::BAD_REQUEST, "message must not be empty").into_response()
            }
            Self::Refused(Refusal::TooManyImages) => {
                core_response(spool_core::Error::TooManyImages)
            }
            Self::Refused(Refusal::Busy) => {
                (StatusCode::CONFLICT, "the manager is still working").into_response()
            }
            Self::Refused(Refusal::NothingToAnswer) => {
                (StatusCode::CONFLICT, "the manager is not asking anything").into_response()
            }
            Self::Refused(Refusal::NotWorking) => (
                StatusCode::CONFLICT,
                "the manager is not working on anything",
            )
                .into_response(),
            Self::Refused(Refusal::Claude(message)) => {
                (StatusCode::BAD_GATEWAY, message).into_response()
            }
            Self::Forbidden(message) => (StatusCode::FORBIDDEN, message).into_response(),
            Self::Failed(message) => {
                error!(message, "request failed");
                (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
            }
            Self::BadRequest(message) => (StatusCode::BAD_REQUEST, message).into_response(),
        }
    }
}

fn core_response(err: spool_core::Error) -> Response {
    use spool_core::Error;

    match err {
        err @ (Error::EmptyMessage
        | Error::UnsupportedImage
        | Error::TooManyImages
        | Error::EmptyTitle
        | Error::DueBeforeStart
        | Error::SelfDependency
        | Error::DependencyAcrossTasks
        | Error::DependencyCycle
        | Error::EmptyRequest
        | Error::ItemOfAnotherTask
        | Error::EmptyFolder
        | Error::EmptyName) => (StatusCode::BAD_REQUEST, err.to_string()).into_response(),
        err @ (Error::DuplicateRef(_) | Error::ChatClosed(_)) => {
            (StatusCode::CONFLICT, err.to_string()).into_response()
        }
        err @ Error::ImageTooLarge => {
            (StatusCode::PAYLOAD_TOO_LARGE, err.to_string()).into_response()
        }
        err @ (Error::TaskNotFound(_)
        | Error::ItemNotFound(_)
        | Error::RequestNotFound(_)
        | Error::ChatNotFound(_)
        | Error::ImageNotFound(_)) => (StatusCode::NOT_FOUND, err.to_string()).into_response(),
        Error::Database(err) => {
            error!(%err, "database error");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}
