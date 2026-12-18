mod cli;
mod error;
mod events;
mod http;
mod manager;
mod routes;
mod terminal;
mod usage;

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use events::Events;
use http::AppState;
use manager::{Folders, Managers};
use spool_core::chat::ChatService;
use spool_core::db;
use spool_core::items::ItemService;
use spool_core::requests::RequestService;
use spool_core::settings::SettingsService;
use spool_core::standalone::StandaloneService;
use spool_core::tasks::TaskService;
use spool_core::usage::UsageService;
use terminal::Terminals;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::info;
use tracing_subscriber::EnvFilter;
use usage::PlanUsage;

const DEFAULT_ADDR: &str = "127.0.0.1:7878";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let db_path = db::default_path()?;
    let pool = db::open(&db_path).await?;
    info!(path = %db_path.display(), "database ready");

    let addr = listen_addr()?;
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;

    info!(%addr, build = spool_api::BUILD, "spoold listening");
    cli::warn_unless_ok(&cli::check(&manager::path_with_spool()).await);

    let events = Events::new();
    let manager_config = manager::Config {
        program: std::env::var_os("SPOOL_CLAUDE").unwrap_or_else(|| "claude".into()),
        dir: manager_dir(&db_path),
        spool_addr: addr.to_string(),
    };
    let tasks = TaskService::new(pool.clone());
    let settings = SettingsService::new(pool.clone());
    let chats = StandaloneService::new(pool.clone());
    let folders = Folders::new(
        manager_config,
        tasks.clone(),
        settings.clone(),
        chats.clone(),
    );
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
    let state = AppState {
        items,
        requests: RequestService::new(pool.clone()),
        tasks,
        settings,
        chats,
        chat,
        events: events.clone(),
        managers,
        terminals: Terminals::new(folders),
        usage,
    };

    axum::serve(listener, http::router(state))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            // Open event streams would otherwise keep the server from stopping.
            events.close();
        })
        .await
        .context("server error")?;

    pool.close().await;
    info!("spoold stopped");

    Ok(())
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
}

// The manager's folder sits next to the database unless SPOOL_MANAGER_DIR says otherwise.
fn manager_dir(db_path: &Path) -> PathBuf {
    match std::env::var_os("SPOOL_MANAGER_DIR") {
        Some(dir) => dir.into(),
        None => db_path.with_file_name("manager"),
    }
}

fn listen_addr() -> anyhow::Result<SocketAddr> {
    let raw = std::env::var("SPOOL_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_owned());
    raw.parse()
        .with_context(|| format!("invalid SPOOL_ADDR: {raw}"))
}

async fn shutdown_signal() {
    let mut sigterm = signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
    let mut sigint = signal(SignalKind::interrupt()).expect("failed to install SIGINT handler");

    tokio::select! {
        _ = sigterm.recv() => info!("received SIGTERM, shutting down"),
        _ = sigint.recv() => info!("received SIGINT, shutting down"),
    }
}
