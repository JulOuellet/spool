use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use chrono::Local;
use spool_api::tasks::{CreateTask, ListTasks, SetDueDate, SetStatus, Status, TaskView};
use spool_core::tasks::{self as core, NewTask, TaskService};

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    // `{task}` is a ref or an id.
    Router::new()
        .route("/tasks", get(list).post(create))
        .route("/tasks/{task}", delete(remove))
        .route("/tasks/{task}/status", put(set_status))
        .route("/tasks/{task}/due-date", put(set_due_date))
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

async fn list(
    State(tasks): State<TaskService>,
    Query(query): Query<ListTasks>,
) -> Result<Json<Vec<TaskView>>, ApiError> {
    let tasks = tasks.list(query.archived).await?;
    Ok(Json(tasks.into_iter().map(task_view).collect()))
}

async fn set_status(
    State(tasks): State<TaskService>,
    Path(task): Path<String>,
    Json(body): Json<SetStatus>,
) -> Result<Json<TaskView>, ApiError> {
    let task = tasks.set_status(&task, core_status(body.status)).await?;
    Ok(Json(task_view(task)))
}

async fn set_due_date(
    State(tasks): State<TaskService>,
    Path(task): Path<String>,
    Json(body): Json<SetDueDate>,
) -> Result<Json<TaskView>, ApiError> {
    let task = tasks.set_due_date(&task, body.due_date).await?;
    Ok(Json(task_view(task)))
}

async fn remove(
    State(tasks): State<TaskService>,
    Path(task): Path<String>,
) -> Result<StatusCode, ApiError> {
    tasks.delete(&task).await?;
    Ok(StatusCode::NO_CONTENT)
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

fn core_status(status: Status) -> core::Status {
    match status {
        Status::Open => core::Status::Open,
        Status::Done => core::Status::Done,
        Status::Archived => core::Status::Archived,
    }
}

fn status_view(status: core::Status) -> Status {
    match status {
        core::Status::Open => Status::Open,
        core::Status::Done => Status::Done,
        core::Status::Archived => Status::Archived,
    }
}
