use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Local;
use spool_api::tasks::{CreateTask, Status, TaskView};
use spool_core::tasks::{self as core, NewTask, TaskService};

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/tasks", get(list).post(create))
}

async fn create(
    State(tasks): State<TaskService>,
    Json(body): Json<CreateTask>,
) -> Result<(StatusCode, Json<TaskView>), ApiError> {
    let new = NewTask {
        title: body.title,
        reference: body.reference,
        link: body.link,
        start_date: body.start_date,
        due_date: body.due_date,
    };
    let task = tasks.create(new, Local::now().date_naive()).await?;
    Ok((StatusCode::CREATED, Json(task_view(task))))
}

async fn list(State(tasks): State<TaskService>) -> Result<Json<Vec<TaskView>>, ApiError> {
    let tasks = tasks.list(false).await?;
    Ok(Json(tasks.into_iter().map(task_view).collect()))
}

fn task_view(task: core::Task) -> TaskView {
    TaskView {
        id: task.id.0,
        reference: task.reference,
        title: task.title,
        link: task.link,
        status: status_view(task.status),
        start_date: task.start_date,
        due_date: task.due_date,
        created_at: task.created_at,
        updated_at: task.updated_at,
    }
}

fn status_view(status: core::Status) -> Status {
    match status {
        core::Status::Open => Status::Open,
        core::Status::Done => Status::Done,
        core::Status::Archived => Status::Archived,
    }
}
