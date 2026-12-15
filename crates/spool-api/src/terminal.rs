use serde::{Deserialize, Serialize};

/// Query parameters of `GET /terminal`, which upgrades to a WebSocket. The shell's output
/// arrives as binary frames; the client sends `ClientMessage`s as JSON text frames.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpenTerminal {
    /// The task whose terminal it is, by ref or id; the root manager's without it.
    pub task: Option<String>,
    /// The standalone chat whose terminal it is, by id. Not together with `task`.
    pub chat: Option<i64>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// What the user typed.
    Input {
        data: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
}
