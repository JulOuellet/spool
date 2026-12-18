use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use chrono::Local;
use spool_api::tasks::{
    CreateTask, EditTask, ListTasks, MoveTask, SetDir, SetDueDate, SetStatus, Status, TaskView,
};
use spool_core::chat::Scope;
use spool_core::tasks::{self as core, NewTask, TaskEdit, TaskService};

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    // `{task}` is a ref or an id.
    Router::new()
        .route("/tasks", get(list).post(create))
        .route("/tasks/{task}", delete(remove).patch(edit))
        .route("/tasks/{task}/status", put(set_status))
        .route("/tasks/{task}/due-date", put(set_due_date))
        .route("/tasks/{task}/dir", put(set_dir))
        .route("/tasks/{task}/position", put(move_to))
}

async fn create(
    State(tasks): State<TaskService>,
    Json(body): Json<CreateTask>,
) -> Result<(StatusCode, Json<TaskView>), ApiError> {
    check_dir(body.dir.as_deref())?;
    let new = NewTask {
        dir: body.dir,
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

async fn edit(
    State(tasks): State<TaskService>,
    Path(task): Path<String>,
    Json(body): Json<EditTask>,
) -> Result<Json<TaskView>, ApiError> {
    let edit = TaskEdit {
        title: body.title,
        reference: body.reference,
        link: body.link,
        start_date: body.start_date,
        due_date: body.due_date,
    };
    Ok(Json(task_view(tasks.edit(&task, edit).await?)))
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

async fn move_to(
    State(tasks): State<TaskService>,
    Path(task): Path<String>,
    Json(body): Json<MoveTask>,
) -> Result<Json<TaskView>, ApiError> {
    let task = tasks.move_to(&task, body.position).await?;
    Ok(Json(task_view(task)))
}

async fn remove(
    State(state): State<AppState>,
    Path(task): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = state.tasks.find(&task).await?.id;
    state.tasks.delete(&task).await?;
    // The task's conversations went with it, so its manager has nothing left to do.
    state.managers.stop(Scope::Task(id)).await;
    state.terminals.close(Scope::Task(id));
    Ok(StatusCode::NO_CONTENT)
}

async fn set_dir(
    State(state): State<AppState>,
    Path(task): Path<String>,
    Json(body): Json<SetDir>,
) -> Result<Json<TaskView>, ApiError> {
    check_dir(body.dir.as_deref())?;
    let folders = state.managers.folders();
    let before = folders.of_task(&state.tasks.find(&task).await?).await?;
    let task = state.tasks.set_dir(&task, body.dir.as_deref()).await?;
    if folders.of_task(&task).await? != before {
        state.managers.moved(Scope::Task(task.id)).await?;
        state.terminals.close(Scope::Task(task.id));
    }
    Ok(Json(task_view(task)))
}

// A task's manager is started in its folder, so the folder has to be there.
pub(super) fn check_dir(dir: Option<&str>) -> Result<(), ApiError> {
    let Some(dir) = dir.map(str::trim).filter(|dir| !dir.is_empty()) else {
        return Ok(());
    };
    let path = std::path::Path::new(dir);
    if path.is_absolute() && path.is_dir() {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "not an existing folder (an absolute path is needed): {dir}"
        )))
    }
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
        dir: task.dir,
        position: task.position,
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

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, header};
    use tower::ServiceExt;

    use super::*;

    async fn send(app: &Router, method: Method, path: &str, body: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn listed(app: &Router) -> Vec<(String, i64)> {
        let (_, body) = send(app, Method::GET, "/tasks?archived=true", "").await;
        let tasks: Vec<TaskView> = serde_json::from_str(&body).unwrap();
        tasks
            .into_iter()
            .map(|task| (task.title, task.position))
            .collect()
    }

    #[tokio::test]
    async fn tasks_are_listed_in_the_order_the_user_gave_them() {
        let app = crate::http::router(crate::http::test_state().await);
        for body in [
            r#"{"title": "one", "ref": "A-1"}"#,
            r#"{"title": "two"}"#,
            r#"{"title": "three"}"#,
        ] {
            let (status, _) = send(&app, Method::POST, "/tasks", body).await;
            assert_eq!(status, StatusCode::CREATED);
        }

        let (status, body) =
            send(&app, Method::PUT, "/tasks/3/position", r#"{"position": 1}"#).await;
        assert_eq!(status, StatusCode::OK);
        let moved: TaskView = serde_json::from_str(&body).unwrap();
        assert_eq!((moved.id, moved.position), (3, 1));

        let by_ref = send(
            &app,
            Method::PUT,
            "/tasks/A-1/position",
            r#"{"position": 9}"#,
        );
        assert_eq!(by_ref.await.0, StatusCode::OK);
        let order =
            [("three", 1), ("two", 2), ("one", 3)].map(|(title, at)| (title.to_owned(), at));
        assert_eq!(listed(&app).await, order);

        let unknown = send(&app, Method::PUT, "/tasks/9/position", r#"{"position": 1}"#);
        assert_eq!(unknown.await.0, StatusCode::NOT_FOUND);
    }
}
