use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use spool_api::usage::UsageView;

use crate::error::ApiError;
use crate::http::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/usage", get(usage))
}

/// The plan's usage as last reported, after asking Claude Code again if that was a
/// while ago.
async fn usage(State(state): State<AppState>) -> Result<Json<UsageView>, ApiError> {
    state.managers.refresh_usage().await;
    Ok(Json(state.usage.view().await?))
}
