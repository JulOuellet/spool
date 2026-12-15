use std::convert::Infallible;

use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::Stream;
use futures_util::stream;
use spool_api::chat::{ChatChanged, ChatDelta};
use spool_core::chat::Scope;
use tokio::sync::broadcast::{self, error::RecvError};

// How many signals a slow client may fall behind before it is told to refetch.
const BUFFER: usize = 64;

#[derive(Debug, Clone)]
enum Signal {
    BoardChanged,
    ChatChanged(Scope),
    ChatDelta(Scope, String),
    UsageChanged,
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

    /// The conversation with a manager changed; clients refetch it.
    pub fn chat_changed(&self, scope: Scope) {
        let _ = self.sender.send(Signal::ChatChanged(scope));
    }

    /// A manager wrote the next piece of its reply.
    pub fn chat_delta(&self, scope: Scope, text: String) {
        let _ = self.sender.send(Signal::ChatDelta(scope, text));
    }

    /// What is known of the plan's usage changed; clients refetch it.
    pub fn usage_changed(&self) {
        let _ = self.sender.send(Signal::UsageChanged);
    }

    /// Says how many signals were sent since it was last asked.
    #[cfg(test)]
    pub fn counter(&self) -> impl FnMut() -> usize {
        let mut receiver = self.sender.subscribe();
        move || std::iter::from_fn(|| receiver.try_recv().ok()).count()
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
                Ok(Signal::ChatChanged(scope)) => chat_changed(scope),
                Ok(Signal::ChatDelta(scope, text)) => SseEvent::default()
                    .event("chat_delta")
                    .json_data(ChatDelta {
                        task_id: task_id(scope),
                        chat_id: chat_id(scope),
                        text,
                    })
                    .unwrap_or_else(|_| chat_changed(scope)),
                Ok(Signal::UsageChanged) => named("usage_changed"),
                Ok(Signal::Closing) | Err(RecvError::Closed) => return None,
            };
            Some((Ok(event), receiver))
        });
        Sse::new(stream).keep_alive(KeepAlive::default())
    }
}

fn chat_changed(scope: Scope) -> SseEvent {
    let payload = ChatChanged {
        task_id: task_id(scope),
        chat_id: chat_id(scope),
    };
    SseEvent::default()
        .event("chat_changed")
        .json_data(payload)
        .unwrap_or_else(|_| named("chat_changed"))
}

fn task_id(scope: Scope) -> Option<i64> {
    scope.task_id().map(|id| id.0)
}

fn chat_id(scope: Scope) -> Option<i64> {
    scope.standalone_id().map(|id| id.0)
}

fn named(event: &str) -> SseEvent {
    SseEvent::default().event(event).data("{}")
}
