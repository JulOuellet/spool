use axum::extract::{FromRef, Request, State};
use axum::http::{HeaderValue, Method, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use spool_api::Health;
use spool_core::chat::ChatService;
use spool_core::items::ItemService;
use spool_core::requests::RequestService;
use spool_core::settings::SettingsService;
use spool_core::standalone::StandaloneService;
use spool_core::tasks::TaskService;
use tower_http::cors::CorsLayer;

use crate::events::Events;
use crate::manager::Managers;
use crate::routes;
use crate::terminal::Terminals;
use crate::usage::PlanUsage;

// The Vite dev server, and the origin the Electron shell serves the built app from.
pub const ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:5173", "spool://app"];

#[derive(Clone)]
pub struct AppState {
    pub items: ItemService,
    pub requests: RequestService,
    pub tasks: TaskService,
    pub settings: SettingsService,
    pub chats: StandaloneService,
    pub chat: ChatService,
    pub events: Events,
    pub managers: Managers,
    pub terminals: Terminals,
    pub usage: PlanUsage,
}

// Lets a handler ask for just the service it needs with `State<ItemService>`.
impl FromRef<AppState> for ItemService {
    fn from_ref(state: &AppState) -> Self {
        state.items.clone()
    }
}

impl FromRef<AppState> for RequestService {
    fn from_ref(state: &AppState) -> Self {
        state.requests.clone()
    }
}

impl FromRef<AppState> for TaskService {
    fn from_ref(state: &AppState) -> Self {
        state.tasks.clone()
    }
}

impl FromRef<AppState> for StandaloneService {
    fn from_ref(state: &AppState) -> Self {
        state.chats.clone()
    }
}

impl FromRef<AppState> for ChatService {
    fn from_ref(state: &AppState) -> Self {
        state.chat.clone()
    }
}

impl FromRef<AppState> for Events {
    fn from_ref(state: &AppState) -> Self {
        state.events.clone()
    }
}

impl FromRef<AppState> for Managers {
    fn from_ref(state: &AppState) -> Self {
        state.managers.clone()
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/events", get(events))
        .merge(routes::chat::router())
        .merge(routes::items::router())
        .merge(routes::requests::router())
        .merge(routes::settings::router())
        .merge(routes::standalone::router())
        .merge(routes::tasks::router())
        .merge(routes::terminal::router())
        .merge(routes::usage::router())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            announce_changes,
        ))
        .merge(routes::chat::unannounced())
        .with_state(state)
        .layer(cors())
}

async fn events(State(events): State<Events>) -> impl IntoResponse {
    events.stream()
}

// Every request that changed something is announced to the connected clients.
async fn announce_changes(State(events): State<Events>, request: Request, next: Next) -> Response {
    let writes = matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let response = next.run(request).await;
    if writes && response.status().is_success() {
        events.board_changed();
    }
    response
}

fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(ALLOWED_ORIGINS.map(HeaderValue::from_static))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::CONTENT_TYPE])
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

/// A whole daemon on a scratch database, for tests of the routes. Its managers run the
/// stand-in for Claude Code.
#[cfg(test)]
pub async fn test_state() -> AppState {
    use spool_core::usage::UsageService;

    use crate::manager::{Config, Folders};

    let dir = std::env::temp_dir().join(format!("spool-test-{}", uuid::Uuid::new_v4()));
    let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
    let config = Config {
        program: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-claude.sh").into(),
        dir: dir.join("manager"),
        spool_addr: "127.0.0.1:1".into(),
    };
    let events = Events::new();
    let tasks = TaskService::new(pool.clone());
    let settings = SettingsService::new(pool.clone());
    let chats = StandaloneService::new(pool.clone());
    let folders = Folders::new(config, tasks.clone(), settings.clone(), chats.clone());
    let chat = ChatService::new(pool.clone());
    let usage = PlanUsage::new(UsageService::new(pool.clone()), events.clone());
    let items = ItemService::new(pool.clone());
    let managers = Managers::new(
        folders.clone(),
        chat.clone(),
        items.clone(),
        events.clone(),
        usage.clone(),
    );
    AppState {
        items,
        requests: RequestService::new(pool),
        tasks,
        settings,
        chats,
        chat,
        events,
        managers,
        terminals: Terminals::new(folders),
        usage,
    }
}
