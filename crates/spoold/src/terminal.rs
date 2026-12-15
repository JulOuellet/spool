//! Terminals: one shell per chat, running in a pseudo-terminal in the folder of that
//! chat's manager. A shell is started when its terminal is first opened and keeps running
//! while nobody looks at it; whoever opens it again is first sent its recent output.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use spool_core::chat::Scope;
use tokio::sync::broadcast;
use tracing::warn;

use crate::manager::{Config, Folders, path_with_spool};

// How much past output a terminal keeps for whoever opens it next.
const KEPT_OUTPUT: usize = 256 * 1024;
const READ_BUFFER: usize = 8 * 1024;
// Chunks a viewer may fall behind by before it starts missing output.
const LIVE_BUFFER: usize = 1024;
const DEFAULT_SIZE: Size = Size { cols: 80, rows: 24 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    /// `None` when either side is missing or zero, which a pseudo-terminal cannot have.
    pub fn new(cols: Option<u16>, rows: Option<u16>) -> Option<Self> {
        match (cols?, rows?) {
            (0, _) | (_, 0) => None,
            (cols, rows) => Some(Self { cols, rows }),
        }
    }
}

impl From<Size> for PtySize {
    fn from(size: Size) -> Self {
        Self {
            cols: size.cols,
            rows: size.rows,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

/// Every terminal whose shell is running.
#[derive(Clone)]
pub struct Terminals {
    folders: Folders,
    open: Arc<Mutex<HashMap<Scope, Terminal>>>,
}

impl Terminals {
    pub fn new(folders: Folders) -> Self {
        Self {
            folders,
            open: Arc::default(),
        }
    }

    /// The scope's terminal. Its shell is started if there is none, or if the last one
    /// has exited.
    pub async fn open(&self, scope: Scope, size: Option<Size>) -> Result<Terminal, String> {
        if let Some(terminal) = lock(&self.open).get(&scope)
            && !terminal.ended()
        {
            return Ok(terminal.clone());
        }
        let dir = self
            .folders
            .of(scope)
            .await
            .map_err(|err| format!("Could not find the folder: {err}"))?;
        let dir = self.folders.prepare(dir)?;
        let size = size.unwrap_or(DEFAULT_SIZE);
        let terminal = Terminal::start(&dir, self.folders.config(), size)
            .map_err(|err| format!("Could not start a shell: {err}"))?;
        lock(&self.open).insert(scope, terminal.clone());
        Ok(terminal)
    }

    /// Ends the scope's shell, if it has one.
    pub fn close(&self, scope: Scope) {
        lock(&self.open).remove(&scope);
    }
}

/// A handle to one running shell, which is killed when the last handle is dropped.
#[derive(Clone)]
pub struct Terminal {
    shell: Arc<Shell>,
}

struct Shell {
    input: Mutex<Box<dyn Write + Send>>,
    pty: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    output: Arc<Mutex<Output>>,
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Fails when the shell has exited already, which is just as good.
        let _ = lock(&self.killer).kill();
    }
}

/// Guarded as one, so that a new viewer gets the past output and then everything that
/// follows it, with nothing lost or repeated in between.
struct Output {
    past: Vec<u8>,
    /// `None` once the shell has exited.
    live: Option<broadcast::Sender<Vec<u8>>>,
}

impl Terminal {
    fn start(dir: &Path, config: &Config, size: Size) -> anyhow::Result<Self> {
        let pair = native_pty_system().openpty(size.into())?;
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        let mut command = CommandBuilder::new(shell);
        command.cwd(dir);
        command.env("TERM", "xterm-256color");
        command.env("PATH", path_with_spool());
        command.env("SPOOL_ADDR", &config.spool_addr);
        let mut child = pair.slave.spawn_command(command)?;
        // The shell holds its own end; keeping ours open would hide its exit.
        drop(pair.slave);

        let (live, _) = broadcast::channel(LIVE_BUFFER);
        let output = Arc::new(Mutex::new(Output {
            past: Vec::new(),
            live: Some(live),
        }));
        let reader = pair.master.try_clone_reader()?;
        // Reading a pseudo-terminal blocks, so it has a thread of its own, which ends
        // with the shell.
        std::thread::spawn({
            let output = Arc::clone(&output);
            move || forward(reader, &output)
        });
        let killer = child.clone_killer();
        // Collects the exit status, so that no zombie process is left behind.
        std::thread::spawn(move || child.wait());

        Ok(Self {
            shell: Arc::new(Shell {
                input: Mutex::new(pair.master.take_writer()?),
                pty: Mutex::new(pair.master),
                killer: Mutex::new(killer),
                output,
            }),
        })
    }

    /// The output so far, and a receiver of what follows unless the shell has exited.
    pub fn attach(&self) -> (Vec<u8>, Option<broadcast::Receiver<Vec<u8>>>) {
        let output = lock(&self.shell.output);
        let live = output.live.as_ref().map(broadcast::Sender::subscribe);
        (output.past.clone(), live)
    }

    pub fn ended(&self) -> bool {
        lock(&self.shell.output).live.is_none()
    }

    /// Passes on what the user typed.
    pub fn write(&self, data: &[u8]) {
        let mut input = lock(&self.shell.input);
        if let Err(err) = input.write_all(data).and_then(|()| input.flush()) {
            warn!(%err, "could not write to a terminal");
        }
    }

    pub fn resize(&self, size: Size) {
        if let Err(err) = lock(&self.shell.pty).resize(size.into()) {
            warn!(%err, "could not resize a terminal");
        }
    }
}

/// Copies the shell's output to the viewers until the shell exits.
fn forward(mut reader: Box<dyn Read + Send>, output: &Mutex<Output>) {
    let mut buffer = [0; READ_BUFFER];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let chunk = &buffer[..read];
        let mut output = lock(output);
        output.past.extend_from_slice(chunk);
        let excess = output.past.len().saturating_sub(KEPT_OUTPUT);
        output.past.drain(..excess);
        if let Some(live) = &output.live {
            // Fails when nobody is looking, which is fine.
            let _ = live.send(chunk.to_vec());
        }
    }
    lock(output).live = None;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere must not take the terminals down with it.
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use spool_core::settings::SettingsService;
    use spool_core::standalone::{NewStandalone, StandaloneService};
    use spool_core::tasks::TaskService;
    use uuid::Uuid;

    use super::*;

    async fn terminals() -> (Terminals, std::path::PathBuf) {
        let (terminals, folder, _) = terminals_and_chats().await;
        (terminals, folder)
    }

    async fn terminals_and_chats() -> (Terminals, std::path::PathBuf, StandaloneService) {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        let config = Config {
            program: "claude".into(),
            dir: dir.join("manager"),
            spool_addr: "127.0.0.1:1".into(),
        };
        let chats = StandaloneService::new(pool.clone());
        let folders = Folders::new(
            config,
            TaskService::new(pool.clone()),
            SettingsService::new(pool),
            chats.clone(),
        );
        (Terminals::new(folders), dir.join("manager"), chats)
    }

    /// Everything the terminal printed, once it contains `wanted`.
    async fn output_with(terminal: &Terminal, wanted: &str) -> String {
        for _ in 0..200 {
            let text = String::from_utf8_lossy(&terminal.attach().0).into_owned();
            if text.contains(wanted) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the terminal never printed {wanted:?}");
    }

    #[tokio::test]
    async fn a_shell_runs_commands_in_the_managers_folder() {
        let (terminals, folder) = terminals().await;
        let terminal = terminals.open(Scope::Root, None).await.unwrap();

        // Split so that the echoed command itself does not match.
        terminal.write(b"echo in-$(basename $PWD)-fol''der\n");
        output_with(&terminal, "in-manager-folder").await;

        assert!(folder.is_dir());
    }

    #[tokio::test]
    async fn a_standalone_chat_has_a_shell_in_its_folder_unless_it_is_closed() {
        let (terminals, _, chats) = terminals_and_chats().await;
        let folder = std::env::temp_dir().join(format!("spool-test-chat-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let new = NewStandalone {
            dir: folder.to_string_lossy().into_owned(),
            model: None,
        };
        let chat = chats.create(new).await.unwrap();
        let scope = Scope::Standalone(chat.id);

        let terminal = terminals.open(scope, None).await.unwrap();
        terminal.write(b"echo in-$(basename $PWD)-fol''der\n");
        let name = folder.file_name().unwrap().to_string_lossy();
        output_with(&terminal, &format!("in-{name}-folder")).await;

        chats.set_closed(chat.id, true).await.unwrap();
        terminals.close(scope);
        let refused = terminals.open(scope, None).await;
        assert!(refused.is_err_and(|message| message.contains("closed")));
    }

    #[tokio::test]
    async fn the_same_shell_is_found_again_until_it_exits() {
        let (terminals, _) = terminals().await;
        let terminal = terminals.open(Scope::Root, None).await.unwrap();
        terminal.write(b"export MARK=kept\n");
        let again = terminals.open(Scope::Root, None).await.unwrap();
        again.write(b"echo mark-is-$MARK\n");
        output_with(&again, "mark-is-kept").await;

        again.write(b"exit\n");
        for _ in 0..200 {
            if again.ended() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(again.ended());

        let fresh = terminals.open(Scope::Root, None).await.unwrap();
        fresh.write(b"echo mark-is-${MARK:-gone}\n");
        output_with(&fresh, "mark-is-gone").await;
    }

    #[tokio::test]
    async fn a_viewer_gets_what_follows_and_the_size_can_change() {
        let (terminals, _) = terminals().await;
        let terminal = terminals.open(Scope::Root, None).await.unwrap();
        let (_, live) = terminal.attach();
        let mut live = live.unwrap();

        terminal.resize(Size {
            cols: 132,
            rows: 40,
        });
        terminal.write(b"echo size-$(stty size | tr ' ' x)\n");

        let mut seen = String::new();
        while !seen.contains("size-40x132") {
            let chunk = tokio::time::timeout(Duration::from_secs(5), live.recv())
                .await
                .expect("the size was never printed")
                .unwrap();
            seen.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
}
