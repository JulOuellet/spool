use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A standalone chat: one that belongs to no task. The chat routes address it with
/// `?chat=<id>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandaloneView {
    pub id: i64,
    pub name: String,
    /// The folder its Claude Code runs in.
    pub dir: String,
    pub created_at: DateTime<Utc>,
    /// Set while the chat is closed: it is kept, but runs nothing and takes no message.
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateStandalone {
    /// An existing folder, as an absolute path. The chat is named after it.
    pub dir: String,
    /// A `value` of one of Claude Code's models; left out, Claude Code decides.
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameStandalone {
    pub name: String,
}

/// Closes a chat, which stops its Claude Code and its terminal and keeps its conversation,
/// or reopens it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SetClosed {
    pub closed: bool,
}
