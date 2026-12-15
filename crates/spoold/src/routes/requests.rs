use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use spool_api::requests::{CreateRequest, HandleRequest, MoveRequest, Raiser, RequestView};
use spool_core::chat::Scope;
use spool_core::items::ItemId;
use spool_core::requests::{self as core, NewRequest, Place, RequestId, RequestService};
use spool_core::standalone::StandaloneId;
use spool_core::tasks::TaskId;

use crate::error::ApiError;
use crate::http::AppState;

// The queue: what is needed from the user, as requests.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/queue", get(list).post(raise))
        .route("/queue/{id}", delete(withdraw))
        .route("/queue/{id}/handled", post(handle))
        .route("/queue/{id}/position", put(move_to))
}

async fn list(State(requests): State<RequestService>) -> Result<Json<Vec<RequestView>>, ApiError> {
    let requests = requests.list().await?;
    Ok(Json(requests.into_iter().map(request_view).collect()))
}

async fn raise(
    State(requests): State<RequestService>,
    Json(body): Json<CreateRequest>,
) -> Result<(StatusCode, Json<RequestView>), ApiError> {
    let new = NewRequest {
        body: body.body,
        raised_by: match body.raised_by {
            Raiser::User => core::Raiser::User,
            Raiser::RootManager => core::Raiser::Manager(Scope::Root),
            Raiser::TaskManager { task_id } => core::Raiser::Manager(Scope::Task(TaskId(task_id))),
            Raiser::StandaloneChat { chat_id } => {
                core::Raiser::Manager(Scope::Standalone(StandaloneId(chat_id)))
            }
        },
        task: body.task,
        item: body.item.map(ItemId),
        place: body.position.map_or(Place::End, Place::At),
    };
    let request = requests.raise(new).await?;
    Ok((StatusCode::CREATED, Json(request_view(request))))
}

async fn handle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<HandleRequest>,
) -> Result<StatusCode, ApiError> {
    let request = state.requests.close(RequestId(id)).await?;
    let reply = body.reply.as_deref();
    state.managers.handled(&request, reply).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Taken back by whoever raised it: nobody is told.
async fn withdraw(
    State(requests): State<RequestService>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    requests.close(RequestId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn move_to(
    State(requests): State<RequestService>,
    Path(id): Path<i64>,
    Json(body): Json<MoveRequest>,
) -> Result<Json<RequestView>, ApiError> {
    let request = requests.move_to(RequestId(id), body.position).await?;
    Ok(Json(request_view(request)))
}

fn request_view(request: core::Request) -> RequestView {
    RequestView {
        id: request.id.0,
        body: request.body,
        raised_by: match request.raised_by {
            core::Raiser::User => Raiser::User,
            core::Raiser::Manager(Scope::Root) => Raiser::RootManager,
            core::Raiser::Manager(Scope::Task(task)) => Raiser::TaskManager { task_id: task.0 },
            core::Raiser::Manager(Scope::Standalone(chat)) => {
                Raiser::StandaloneChat { chat_id: chat.0 }
            }
        },
        task_id: request.task_id.map(|id| id.0),
        item_id: request.item_id.map(|id| id.0),
        position: request.position,
        created_at: request.created_at,
    }
}
