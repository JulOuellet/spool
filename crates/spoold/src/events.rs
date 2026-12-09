use std::convert::Infallible;

use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::Stream;
use futures_util::stream;
use tokio::sync::broadcast::{self, error::RecvError};

// How many signals a slow client may fall behind before it is told to refetch.
const BUFFER: usize = 64;

#[derive(Debug, Clone, Copy)]
enum Signal {
    BoardChanged,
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

    /// Ends every open stream, so that the server can shut down.
    pub fn close(&self) {
        let _ = self.sender.send(Signal::Closing);
    }

    pub fn stream(&self) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>> + use<>> {
        let stream = stream::unfold(self.sender.subscribe(), |mut receiver| async move {
            match receiver.recv().await {
                // A client that fell behind missed changes, so it must refetch too.
                Ok(Signal::BoardChanged) | Err(RecvError::Lagged(_)) => {
                    let event = SseEvent::default().event("board_changed").data("{}");
                    Some((Ok(event), receiver))
                }
                Ok(Signal::Closing) | Err(RecvError::Closed) => None,
            }
        });
        Sse::new(stream).keep_alive(KeepAlive::default())
    }
}
