pub mod chat;
pub mod items;
pub mod requests;
pub mod settings;
pub mod standalone;
pub mod tasks;
pub mod terminal;
pub mod usage;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub status: String,
    pub version: String,
}
