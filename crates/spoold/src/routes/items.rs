use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use spool_api::items::{AddDependency, CreateItem, ItemView, SetStatus, Status};
use spool_core::items::{self as core, ItemId, ItemService};

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/items", get(list).post(create))
        .route("/items/{id}", delete(remove))
        .route("/items/{id}/status", put(set_status))
        .route("/items/{id}/dependencies", post(add_dependency))
        .route(
            "/items/{id}/dependencies/{depends_on}",
            delete(remove_dependency),
        )
}

async fn add_dependency(
    State(items): State<ItemService>,
    Path(id): Path<i64>,
    Json(body): Json<AddDependency>,
) -> Result<Json<ItemView>, ApiError> {
    let item = items
        .add_dependency(ItemId(id), ItemId(body.depends_on))
        .await?;
    Ok(Json(item_view(item)))
}

async fn remove_dependency(
    State(items): State<ItemService>,
    Path((id, depends_on)): Path<(i64, i64)>,
) -> Result<Json<ItemView>, ApiError> {
    let item = items
        .remove_dependency(ItemId(id), ItemId(depends_on))
        .await?;
    Ok(Json(item_view(item)))
}

async fn set_status(
    State(items): State<ItemService>,
    Path(id): Path<i64>,
    Json(body): Json<SetStatus>,
) -> Result<Json<ItemView>, ApiError> {
    let item = items
        .set_status(ItemId(id), core_status(body.status))
        .await?;
    Ok(Json(item_view(item)))
}

async fn remove(
    State(items): State<ItemService>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    items.remove(ItemId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create(
    State(items): State<ItemService>,
    Json(body): Json<CreateItem>,
) -> Result<(StatusCode, Json<ItemView>), ApiError> {
    let item = items.create(&body.title, body.task.as_deref()).await?;
    Ok((StatusCode::CREATED, Json(item_view(item))))
}

async fn list(State(items): State<ItemService>) -> Result<Json<Vec<ItemView>>, ApiError> {
    let items = items.queue().await?;
    Ok(Json(items.into_iter().map(item_view).collect()))
}

fn item_view(item: core::Item) -> ItemView {
    ItemView {
        id: item.id.0,
        task_id: item.task_id.map(|id| id.0),
        title: item.title,
        status: status_view(item.status),
        queue_pos: item.queue_pos,
        depends_on: item.depends_on.into_iter().map(|id| id.0).collect(),
        created_at: item.created_at,
        updated_at: item.updated_at,
    }
}

fn core_status(status: Status) -> core::Status {
    match status {
        Status::Todo => core::Status::Todo,
        Status::InProgress => core::Status::InProgress,
        Status::Blocked => core::Status::Blocked,
        Status::Done => core::Status::Done,
    }
}

fn status_view(status: core::Status) -> Status {
    match status {
        core::Status::Todo => Status::Todo,
        core::Status::InProgress => Status::InProgress,
        core::Status::Blocked => Status::Blocked,
        core::Status::Done => Status::Done,
    }
}
