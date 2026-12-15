use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use spool_api::chat::{
    AnswerApproval, ChatView, CommandsView, ManagerStatus, SendMessage, SetEffort, SetModel,
};
use spool_core::chat::{ChatService, ImageId, MAX_IMAGE_BYTES, MAX_IMAGES, NewImage, Scope};

use super::scope::ScopeQuery;
use crate::error::ApiError;
use crate::http::AppState;
use crate::manager::Managers;

// Room for a full message: its images, a third larger in base64, and the text. Other
// routes keep axum's limit of 2 MiB.
const MAX_MESSAGE_BYTES: usize = MAX_IMAGES * MAX_IMAGE_BYTES / 3 * 4 + 1024 * 1024;

// Every route takes `?task=` (a ref or an id) for that task's manager or `?chat=` (an
// id) for a standalone chat, and means the root manager without them (`ScopeQuery`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/chat", get(view))
        .route("/chat/status", get(statuses))
        .route(
            "/chat/messages",
            post(say).layer(DefaultBodyLimit::max(MAX_MESSAGE_BYTES)),
        )
        .route("/chat/images/{id}", get(image))
        .route("/chat/instructions", post(instruct))
        .route("/chat/approval", post(answer))
        .route("/chat/stop", post(stop))
        .route("/chat/conversations", post(new_conversation))
        .route("/chat/commands", get(commands))
        .route("/chat/model", post(set_model))
        .route("/chat/effort", post(set_effort))
}

// Kept apart to be left out of the layer that announces a change of the board: seeing a
// chat changes nothing there, and `Managers::seen` announces what it did change.
pub fn unannounced() -> Router<AppState> {
    Router::new().route("/chat/seen", post(seen))
}

// Starts the manager's Claude Code when it is not running, to ask it.
async fn commands(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
) -> Result<Json<CommandsView>, ApiError> {
    let manager = state.managers.get(scope).await?;
    Ok(Json(manager.commands().await?))
}

// Done when it answers: Claude Code has agreed to the model by then.
async fn set_model(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
    Json(body): Json<SetModel>,
) -> Result<StatusCode, ApiError> {
    let manager = state.managers.get(scope).await?;
    manager.set_model(body.model).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Done when it answers: Claude Code works at the level by then.
async fn set_effort(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
    Json(body): Json<SetEffort>,
) -> Result<StatusCode, ApiError> {
    let manager = state.managers.get(scope).await?;
    manager.set_effort(body.effort).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn view(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
) -> Result<Json<ChatView>, ApiError> {
    let manager = state.managers.get(scope).await?;
    Ok(Json(manager.view().await?))
}

async fn statuses(State(managers): State<Managers>) -> Result<Json<Vec<ManagerStatus>>, ApiError> {
    Ok(Json(managers.statuses().await?))
}

// The user has the chat in front of them. Starts no manager.
async fn seen(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
) -> Result<StatusCode, ApiError> {
    state.managers.seen(scope).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Accepted, not done: the reply arrives later through the event stream.
async fn say(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
    Json(body): Json<SendMessage>,
) -> Result<StatusCode, ApiError> {
    let images = body
        .images
        .iter()
        .map(|image| {
            let data = BASE64_STANDARD
                .decode(image)
                .map_err(|_| ApiError::BadRequest("an image is not valid base64".into()))?;
            Ok(NewImage::new(data)?)
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let manager = state.managers.get(scope).await?;
    manager.say_with(body.body, images).await?;
    Ok(StatusCode::ACCEPTED)
}

// An image never changes once stored, so clients may keep it.
async fn image(
    State(chat): State<ChatService>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, ApiError> {
    let image = chat.image(ImageId(id)).await?;
    let headers = [
        (header::CONTENT_TYPE, image.media_type.mime()),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
    ];
    Ok((headers, image.data))
}

// What the root manager tells a task's manager. The answer reaches the root manager as a
// message of its own once the task's manager is done.
async fn instruct(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
    Json(body): Json<SendMessage>,
) -> Result<StatusCode, ApiError> {
    if !matches!(scope, Scope::Task(_)) {
        return Err(ApiError::BadRequest(
            "name the task whose manager is meant".into(),
        ));
    }
    let manager = state.managers.get(scope).await?;
    manager.hear(body.body, Scope::Root).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn answer(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
    Json(body): Json<AnswerApproval>,
) -> Result<StatusCode, ApiError> {
    let manager = state.managers.get(scope).await?;
    manager.answer(body.allow).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn stop(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
) -> Result<StatusCode, ApiError> {
    let manager = state.managers.get(scope).await?;
    manager.stop().await?;
    Ok(StatusCode::ACCEPTED)
}

async fn new_conversation(
    State(state): State<AppState>,
    ScopeQuery(scope): ScopeQuery,
) -> Result<StatusCode, ApiError> {
    let manager = state.managers.get(scope).await?;
    manager.new_conversation().await;
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use spool_core::standalone::NewStandalone;

    use super::*;

    // `spool tell` is the root manager's way to a task's manager, and to nobody else.
    #[tokio::test]
    async fn only_a_tasks_manager_can_be_instructed() {
        let state = crate::http::test_state().await;
        let new = NewStandalone {
            dir: std::env::temp_dir().to_string_lossy().into_owned(),
            model: None,
        };
        let chat = state.chats.create(new).await.unwrap();
        let body = || {
            Json(SendMessage {
                body: "report".into(),
                images: Vec::new(),
            })
        };

        for scope in [Scope::Standalone(chat.id), Scope::Root] {
            let told = instruct(State(state.clone()), ScopeQuery(scope), body()).await;
            let refused = told.expect_err("it was told").into_response();
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        }
        assert!(state.managers.statuses().await.unwrap().is_empty());
    }
}
