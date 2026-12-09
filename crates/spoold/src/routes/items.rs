use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use spool_api::items::{CreateItem, ItemView, Status};
use spool_core::items::{self as core, ItemService};

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/items", get(list).post(create))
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
        created_at: item.created_at,
        updated_at: item.updated_at,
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
