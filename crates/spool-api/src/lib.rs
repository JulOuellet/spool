pub mod chat;
pub mod items;
pub mod requests;
pub mod settings;
pub mod standalone;
pub mod tasks;
pub mod terminal;
pub mod usage;

use serde::{Deserialize, Serialize};

/// The commit this crate was built from (see `build.rs`). spoold and the CLI both take it
/// from here, so two binaries of one build agree and binaries of different commits do not.
pub const BUILD: &str = env!("SPOOL_BUILD");

/// The request header in which the CLI names its build.
pub const BUILD_HEADER: &str = "x-spool-build";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub status: String,
    pub version: String,
    /// The build of spoold.
    pub build: String,
    /// The `spool` command that spoold's managers find on their path.
    pub cli: CliState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CliState {
    /// It is of spoold's build.
    Ok,
    /// It is of another build, named when it could say which.
    Mismatch { found: Option<String> },
    /// There is none.
    Missing,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_says_what_the_cli_is() {
        let health = Health {
            status: "ok".into(),
            version: "0.1.0".into(),
            build: "abc".into(),
            cli: CliState::Mismatch {
                found: Some("def".into()),
            },
        };
        assert_eq!(
            serde_json::to_value(&health).unwrap(),
            serde_json::json!({
                "status": "ok",
                "version": "0.1.0",
                "build": "abc",
                "cli": { "state": "mismatch", "found": "def" },
            })
        );
        assert_eq!(
            serde_json::to_value(CliState::Ok).unwrap(),
            serde_json::json!({ "state": "ok" })
        );
    }
}
