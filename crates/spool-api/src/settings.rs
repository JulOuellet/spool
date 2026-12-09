use serde::{Deserialize, Serialize};

/// The settings of the whole board, read and saved as one document.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// The folder a task's manager runs in when the task has none of its own. Must be an
    /// absolute path; `null` unsets it.
    pub default_task_dir: Option<String>,
}
