use axum::extract::FromRef;
use axum::http::{HeaderValue, Method, header};
use axum::{Json, Router, routing::get};
use spool_api::Health;
use spool_core::items::ItemService;
use spool_core::tasks::TaskService;
use tower_http::cors::CorsLayer;

use crate::routes;

// The Vite dev server, and the origin Tauri serves a bundled app from.
const ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:5173", "tauri://localhost"];

#[derive(Clone)]
pub struct AppState {
    pub items: ItemService,
    pub tasks: TaskService,
}

// Lets a handler ask for just the service it needs with `State<ItemService>`.
impl FromRef<AppState> for ItemService {
    fn from_ref(state: &AppState) -> Self {
        state.items.clone()
    }
}

impl FromRef<AppState> for TaskService {
    fn from_ref(state: &AppState) -> Self {
        state.tasks.clone()
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .merge(routes::items::router())
        .merge(routes::tasks::router())
        .with_state(state)
        .layer(cors())
}

fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(ALLOWED_ORIGINS.map(HeaderValue::from_static))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE])
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}
