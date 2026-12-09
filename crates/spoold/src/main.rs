mod error;
mod events;
mod http;
mod routes;

use std::io::IsTerminal;
use std::net::SocketAddr;

use anyhow::Context;
use events::Events;
use http::AppState;
use spool_core::db;
use spool_core::items::ItemService;
use spool_core::tasks::TaskService;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::info;
use tracing_subscriber::EnvFilter;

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

    info!(%addr, version = env!("CARGO_PKG_VERSION"), "spoold listening");

    let events = Events::new();
    let state = AppState {
        items: ItemService::new(pool.clone()),
        tasks: TaskService::new(pool.clone()),
        events: events.clone(),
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
