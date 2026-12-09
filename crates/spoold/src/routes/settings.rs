use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use spool_api::settings::Settings;
use spool_core::chat::Scope;
use spool_core::settings as core;

use super::tasks::check_dir;
use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/settings", get(load).put(save))
}

async fn load(State(state): State<AppState>) -> Result<Json<Settings>, ApiError> {
    Ok(Json(view(state.settings.load().await?)))
}

async fn save(
    State(state): State<AppState>,
    Json(body): Json<Settings>,
) -> Result<Json<Settings>, ApiError> {
    check_dir(body.default_task_dir.as_deref())?;
    let before = state.settings.load().await?;
    let saved = state
        .settings
        .save(core::Settings {
            default_task_dir: body.default_task_dir,
        })
        .await?;

    if saved.default_task_dir != before.default_task_dir {
        // Every task without a folder of its own has just moved.
        for task in state.tasks.list(true).await? {
            if task.dir.is_none() {
                state.managers.moved(Scope::Task(task.id)).await?;
                state.terminals.close(Scope::Task(task.id));
            }
        }
    }
    Ok(Json(view(saved)))
}

fn view(settings: core::Settings) -> Settings {
    Settings {
        default_task_dir: settings.default_task_dir,
    }
}
