use std::convert::Infallible;

use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::Stream;
use futures_util::stream;
use spool_api::chat::ChatDelta;
use tokio::sync::broadcast::{self, error::RecvError};

// How many signals a slow client may fall behind before it is told to refetch.
const BUFFER: usize = 64;

#[derive(Debug, Clone)]
enum Signal {
    BoardChanged,
    ChatChanged,
    ChatDelta(String),
    Closing,
}

/// Fans out change notifications to every client connected to `GET /events`.
#[derive(Clone)]
pub struct Events {
    sender: broadcast::Sender<Signal>,
}

impl Events {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(BUFFER);
        Self { sender }
    }

    pub fn board_changed(&self) {
        // Sending fails only when no client is connected, which is fine.
        let _ = self.sender.send(Signal::BoardChanged);
    }

    /// The conversation with the manager changed; clients refetch it.
    pub fn chat_changed(&self) {
        let _ = self.sender.send(Signal::ChatChanged);
    }

    /// The manager wrote the next piece of its reply.
    pub fn chat_delta(&self, text: String) {
        let _ = self.sender.send(Signal::ChatDelta(text));
    }

    /// Ends every open stream, so that the server can shut down.
    pub fn close(&self) {
        let _ = self.sender.send(Signal::Closing);
    }

    pub fn stream(&self) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>> + use<>> {
        let stream = stream::unfold(self.sender.subscribe(), |mut receiver| async move {
            let event = match receiver.recv().await {
                // A client that fell behind missed changes, so it must refetch too.
                Ok(Signal::BoardChanged) | Err(RecvError::Lagged(_)) => named("board_changed"),
                Ok(Signal::ChatChanged) => named("chat_changed"),
                Ok(Signal::ChatDelta(text)) => SseEvent::default()
                    .event("chat_delta")
                    .json_data(ChatDelta { text })
                    .unwrap_or_else(|_| named("chat_changed")),
                Ok(Signal::Closing) | Err(RecvError::Closed) => return None,
            };
            Some((Ok(event), receiver))
        });
        Sse::new(stream).keep_alive(KeepAlive::default())
    }
}

fn named(event: &str) -> SseEvent {
    SseEvent::default().event(event).data("{}")
}
