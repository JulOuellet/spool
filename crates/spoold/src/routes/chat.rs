use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use spool_api::chat::{AnswerApproval, ChatScope, ChatView, ManagerStatus, SendMessage};
use spool_core::chat::Scope;
use spool_core::tasks::TaskService;

use crate::error::ApiError;
use crate::http::AppState;
use crate::manager::{Manager, Managers};

// Every route takes `?task=` (a ref or an id) for that task's manager, and means the
// root manager without it.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/chat", get(view))
        .route("/chat/status", get(statuses))
        .route("/chat/messages", post(say))
        .route("/chat/instructions", post(instruct))
        .route("/chat/approval", post(answer))
        .route("/chat/stop", post(stop))
        .route("/chat/conversations", post(new_conversation))
}

async fn view(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
) -> Result<Json<ChatView>, ApiError> {
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    Ok(Json(manager.view().await?))
}

async fn statuses(State(managers): State<Managers>) -> Json<Vec<ManagerStatus>> {
    Json(managers.statuses().await)
}

// Accepted, not done: the reply arrives later through the event stream.
async fn say(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
    Json(body): Json<SendMessage>,
) -> Result<StatusCode, ApiError> {
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    manager.say(body.body).await?;
    Ok(StatusCode::ACCEPTED)
}

// What the root manager tells a task's manager. The answer reaches the root manager as a
// message of its own once the task's manager is done.
async fn instruct(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
    Json(body): Json<SendMessage>,
) -> Result<StatusCode, ApiError> {
    if scope.task.is_none() {
        return Err(ApiError::BadRequest(
            "name the task whose manager is meant".into(),
        ));
    }
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    manager.hear(body.body, Scope::Root).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn answer(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
    Json(body): Json<AnswerApproval>,
) -> Result<StatusCode, ApiError> {
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    manager.answer(body.allow).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn stop(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
) -> Result<StatusCode, ApiError> {
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    manager.stop().await?;
    Ok(StatusCode::ACCEPTED)
}

async fn new_conversation(
    State(state): State<AppState>,
    Query(scope): Query<ChatScope>,
) -> Result<StatusCode, ApiError> {
    let manager = manager(&state.managers, &state.tasks, scope).await?;
    manager.new_conversation().await;
    Ok(StatusCode::ACCEPTED)
}

async fn manager(
    managers: &Managers,
    tasks: &TaskService,
    scope: ChatScope,
) -> Result<Manager, ApiError> {
    let scope = match scope.task {
        Some(task) => Scope::Task(tasks.find(&task).await?.id),
        None => Scope::Root,
    };
    Ok(managers.get(scope).await?)
}
