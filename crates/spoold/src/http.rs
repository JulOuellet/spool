use axum::http::{HeaderValue, Method, header};
use axum::{Json, Router, routing::get};
use spool_api::Health;
use spool_core::items::ItemService;
use tower_http::cors::CorsLayer;

use crate::routes;

// The Vite dev server, and the origin Tauri serves a bundled app from.
const ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:5173", "tauri://localhost"];

pub fn router(items: ItemService) -> Router {
    Router::new()
        .route("/health", get(health))
        .merge(routes::items::router())
        .with_state(items)
        .layer(cors())
}

fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(ALLOWED_ORIGINS.map(HeaderValue::from_static))
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::CONTENT_TYPE])
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}
