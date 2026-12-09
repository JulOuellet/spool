use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use axum::{Router, routing::get};
use futures_util::{SinkExt, StreamExt};
use spool_api::terminal::{ClientMessage, OpenTerminal};
use spool_core::chat::Scope;
use tokio::sync::broadcast::error::RecvError;

use crate::error::ApiError;
use crate::http::{ALLOWED_ORIGINS, AppState};
use crate::terminal::{Size, Terminal};

pub fn router() -> Router<AppState> {
    Router::new().route("/terminal", get(open))
}

async fn open(
    State(state): State<AppState>,
    Query(query): Query<OpenTerminal>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    // Browsers let any web page open a WebSocket to this machine; CORS does not apply.
    // The origin, which a page cannot forge, tells the app apart from the rest.
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if !origin.is_some_and(|origin| ALLOWED_ORIGINS.contains(&origin)) {
        return Err(ApiError::Forbidden(
            "terminals are only open to the spool app",
        ));
    }

    let scope = match query.task {
        Some(task) => Scope::Task(state.tasks.find(&task).await?.id),
        None => Scope::Root,
    };
    let size = Size::new(query.cols, query.rows);
    let terminal = state
        .terminals
        .open(scope, size)
        .await
        .map_err(ApiError::Failed)?;
    if let Some(size) = size {
        terminal.resize(size);
    }
    Ok(upgrade.on_upgrade(move |socket| relay(socket, terminal)))
}

/// Passes the shell's output to the socket and the socket's messages to the shell, until
/// either side is gone. The shell outlives the socket.
async fn relay(socket: WebSocket, terminal: Terminal) {
    let (mut sink, mut stream) = socket.split();
    let (past, live) = terminal.attach();
    if sink.send(Message::Binary(past.into())).await.is_err() {
        return;
    }
    let Some(mut live) = live else {
        return;
    };

    loop {
        tokio::select! {
            chunk = live.recv() => match chunk {
                Ok(chunk) => {
                    if sink.send(Message::Binary(chunk.into())).await.is_err() {
                        break;
                    }
                }
                // Fell too far behind: some output is skipped.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                    Ok(ClientMessage::Input { data }) => terminal.write(data.as_bytes()),
                    Ok(ClientMessage::Resize { cols, rows }) => {
                        if let Some(size) = Size::new(Some(cols), Some(rows)) {
                            terminal.resize(size);
                        }
                    }
                    Err(_) => {}
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
}
