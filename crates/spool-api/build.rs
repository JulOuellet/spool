use std::path::Path;
use std::process::Command;

// Sets SPOOL_BUILD to the commit this checkout is on, so that spoold and the CLI can tell
// whether they were built from the same sources.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let build = match git(&["rev-parse", "HEAD"]) {
        Some(commit) => {
            // HEAD only changes on a checkout; its log gets a line for every commit, pull
            // and reset too. In a worktree both are outside the checkout, so git is asked
            // where they are.
            for file in ["HEAD", "logs/HEAD"] {
                match git(&["rev-parse", "--git-path", file]) {
                    Some(path) if Path::new(&path).exists() => {
                        println!("cargo:rerun-if-changed={path}");
                    }
                    _ => {}
                }
            }
            commit.chars().take(10).collect()
        }
        // Not a git checkout, or no git: every build then looks the same.
        None => std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION"),
    };
    println!("cargo:rustc-env=SPOOL_BUILD={build}");
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}
