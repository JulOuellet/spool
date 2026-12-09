use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use spool_api::chat::{AnswerApproval, ChatView, SendMessage};

use crate::error::ApiError;
use crate::http::AppState;
use crate::manager::{Manager, Refusal};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/chat", get(view))
        .route("/chat/messages", post(say))
        .route("/chat/approval", post(answer))
        .route("/chat/conversations", post(new_conversation))
}

async fn view(State(manager): State<Manager>) -> Result<Json<ChatView>, ApiError> {
    Ok(Json(manager.view().await?))
}

// Accepted, not done: the reply arrives later through the event stream.
async fn say(
    State(manager): State<Manager>,
    Json(body): Json<SendMessage>,
) -> Result<StatusCode, Refusal> {
    manager.say(body.body).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn answer(
    State(manager): State<Manager>,
    Json(body): Json<AnswerApproval>,
) -> Result<StatusCode, Refusal> {
    manager.answer(body.allow).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn new_conversation(State(manager): State<Manager>) -> StatusCode {
    manager.new_conversation().await;
    StatusCode::ACCEPTED
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self {
            Refusal::EmptyMessage => (StatusCode::BAD_REQUEST, "message must not be empty"),
            Refusal::Busy => (StatusCode::CONFLICT, "the manager is still working"),
            Refusal::NothingToAnswer => {
                (StatusCode::CONFLICT, "the manager is not asking anything")
            }
        }
        .into_response()
    }
}
