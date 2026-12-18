//! Whether a `spool` command is of the same build as this spoold. One that is not may lack
//! commands the managers are told to use, or call routes that have changed.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::process::Stdio;
use std::time::Duration;

use spool_api::{BUILD, CliState};
use tokio::process::Command;
use tokio::time::timeout;
use tracing::warn;

const REBUILD: &str = "Rebuild both with `cargo build`, then restart spoold.";

/// What a CLI of another build is answered, whatever it asked.
pub fn mismatch(cli: &str) -> String {
    format!("spool CLI (built from {cli}) does not match spoold (built from {BUILD}). {REBUILD}")
}

/// Asks the `spool` found on `path` which build it is.
pub async fn check(path: &OsStr) -> CliState {
    let mut command = Command::new("spool");
    command
        .arg("--version")
        .env("PATH", path)
        .stdin(Stdio::null())
        .kill_on_drop(true);

    let output = match timeout(Duration::from_secs(5), command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) if err.kind() == ErrorKind::NotFound => return CliState::Missing,
        _ => return CliState::Mismatch { found: None },
    };
    let said = String::from_utf8_lossy(&output.stdout);
    let found = said.trim().trim_start_matches("spool ").to_owned();

    if !output.status.success() || found.is_empty() {
        CliState::Mismatch { found: None }
    } else if found == BUILD {
        CliState::Ok
    } else {
        CliState::Mismatch { found: Some(found) }
    }
}

pub fn warn_unless_ok(state: &CliState) {
    match state {
        CliState::Ok => {}
        CliState::Mismatch { found } => {
            let found = found.as_deref().unwrap_or("an unknown build");
            warn!(
                "the spool CLI on the managers' path (built from {found}) does not match \
                 spoold (built from {BUILD}). {REBUILD}"
            );
        }
        CliState::Missing => {
            warn!("there is no spool CLI on the managers' path. Build it with `cargo build`.");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    /// A folder holding a `spool` that is this shell script.
    fn folder_with_spool(script: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let spool = dir.join("spool");
        fs::write(&spool, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&spool, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[tokio::test]
    async fn a_cli_of_this_build_is_ok() {
        let dir = folder_with_spool(&format!("echo spool {BUILD}"));

        assert_eq!(check(dir.as_os_str()).await, CliState::Ok);
    }

    #[tokio::test]
    async fn a_cli_of_another_build_is_named() {
        let dir = folder_with_spool("echo spool 0.1.0");

        let found = Some("0.1.0".to_owned());
        assert_eq!(check(dir.as_os_str()).await, CliState::Mismatch { found });
    }

    #[tokio::test]
    async fn a_cli_that_fails_does_not_match() {
        let dir = folder_with_spool("echo spool broken; exit 2");

        let found = None;
        assert_eq!(check(dir.as_os_str()).await, CliState::Mismatch { found });
    }

    #[tokio::test]
    async fn no_cli_is_missing() {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", uuid::Uuid::new_v4()));

        assert_eq!(check(dir.as_os_str()).await, CliState::Missing);
    }
}
