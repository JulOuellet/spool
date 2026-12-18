use axum::extract::{FromRef, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use spool_api::{BUILD, BUILD_HEADER, Health};
use spool_core::chat::ChatService;
use spool_core::items::ItemService;
use spool_core::requests::RequestService;
use spool_core::settings::SettingsService;
use spool_core::standalone::StandaloneService;
use spool_core::tasks::TaskService;
use tower_http::cors::CorsLayer;

use crate::cli;
use crate::events::Events;
use crate::manager::{Managers, path_with_spool};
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
        .layer(middleware::from_fn(refuse_other_builds))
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

// The CLI names its build with every request. One of another build is told so at once,
// whatever it asked: its commands may no longer mean what spoold understands. The app and
// other clients send no such header.
async fn refuse_other_builds(request: Request, next: Next) -> Response {
    match request.headers().get(BUILD_HEADER) {
        Some(theirs) if theirs.as_bytes() != BUILD.as_bytes() => {
            let theirs = String::from_utf8_lossy(theirs.as_bytes());
            (StatusCode::UPGRADE_REQUIRED, cli::mismatch(&theirs)).into_response()
        }
        _ => next.run(request).await,
    }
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
        build: BUILD.into(),
        cli: cli::check(&path_with_spool()).await,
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

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use tower::ServiceExt;

    use super::*;

    async fn answer(path: &str, build: Option<&str>) -> (StatusCode, String) {
        let mut request = Request::builder().uri(path);
        if let Some(build) = build {
            request = request.header(BUILD_HEADER, build);
        }
        let request = request.body(Body::empty()).unwrap();
        let response = router(test_state().await).oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn a_cli_of_another_build_is_refused_whatever_it_asks() {
        for path in ["/items", "/no-such-route"] {
            let (status, body) = answer(path, Some("an-older-build")).await;

            assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
            assert_eq!(body, cli::mismatch("an-older-build"));
        }
    }

    #[tokio::test]
    async fn a_cli_of_this_build_and_clients_that_name_none_are_served() {
        for build in [Some(BUILD), None] {
            let (status, body) = answer("/items", build).await;

            assert_eq!(status, StatusCode::OK);
            assert_eq!(body, "[]");
        }
    }

    #[tokio::test]
    async fn health_names_the_build() {
        let (status, body) = answer("/health", None).await;

        assert_eq!(status, StatusCode::OK);
        let health: Health = serde_json::from_str(&body).unwrap();
        assert_eq!(health.build, BUILD);
    }
}
