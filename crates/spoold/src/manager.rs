//! The manager: a Claude Code process that spoold keeps running and talks to in Claude
//! Code's streaming JSON mode, one JSON document per line in each direction.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Deserialize;
use serde_json::{Value, json};
use spool_api::chat::{ApprovalView, ChatView, MessageView, Role as ApiRole};
use spool_core::chat::{ChatService, Message, Role};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command as Process};
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::events::Events;

const PROMPT: &str = include_str!("manager_prompt.md");
const NOTES: &str = include_str!("manager_notes.md");
// `spool` runs without asking, except for deleting a task.
const SETTINGS: &str =
    r#"{"permissions":{"allow":["Bash(spool:*)"],"ask":["Bash(spool task delete:*)"]}}"#;
const COMMAND_BUFFER: usize = 16;
const SUMMARY_LENGTH: usize = 300;

pub struct Config {
    /// The Claude Code executable.
    pub program: OsString,
    /// The folder the manager runs in. It holds the user's own notes for it.
    pub dir: PathBuf,
    /// Where the manager's `spool` commands find this daemon.
    pub spool_addr: String,
}

/// Why a request to the manager was turned down.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    EmptyMessage,
    Busy,
    NothingToAnswer,
}

/// A handle to the manager. The process itself belongs to a background task, which this
/// handle sends commands to.
#[derive(Clone)]
pub struct Manager {
    commands: mpsc::Sender<Command>,
    state: Arc<Mutex<State>>,
    chat: ChatService,
}

enum Command {
    Say(String),
    Answer { allow: bool },
    NewConversation,
}

/// What the routes and the background task both need to see.
#[derive(Default)]
struct State {
    session: Option<Session>,
    busy: bool,
    draft: String,
    approval: Option<Approval>,
    error: Option<String>,
}

#[derive(Clone)]
struct Session {
    id: String,
    /// Whether Claude Code has saved this conversation, so that it must be resumed
    /// rather than created.
    saved: bool,
}

struct Approval {
    request_id: String,
    tool: String,
    summary: String,
    input: Value,
}

impl Manager {
    /// Picks up the last conversation and starts the background task. Claude Code itself
    /// is only started when the first message is sent.
    pub async fn start(config: Config, chat: ChatService, events: Events) -> anyhow::Result<Self> {
        let session = chat
            .latest_session()
            .await?
            .map(|id| Session { id, saved: true });
        let state = Arc::new(Mutex::new(State {
            session,
            ..State::default()
        }));
        let (commands, inbox) = mpsc::channel(COMMAND_BUFFER);

        let worker = Worker {
            config,
            chat: chat.clone(),
            events,
            state: Arc::clone(&state),
            claude: None,
        };
        tokio::spawn(worker.run(inbox));

        Ok(Self {
            commands,
            state,
            chat,
        })
    }

    pub async fn view(&self) -> spool_core::Result<ChatView> {
        // The lock is released before the database is read.
        let session = lock(&self.state).session.clone();
        let messages = match session {
            Some(session) => self.chat.history(&session.id).await?,
            None => Vec::new(),
        };

        let state = lock(&self.state);
        Ok(ChatView {
            messages: messages.into_iter().map(message_view).collect(),
            busy: state.busy,
            draft: state.draft.clone(),
            approval: state.approval.as_ref().map(|approval| ApprovalView {
                tool: approval.tool.clone(),
                summary: approval.summary.clone(),
            }),
            error: state.error.clone(),
        })
    }

    pub async fn say(&self, body: String) -> Result<(), Refusal> {
        if body.trim().is_empty() {
            return Err(Refusal::EmptyMessage);
        }
        if lock(&self.state).busy {
            return Err(Refusal::Busy);
        }
        self.send(Command::Say(body)).await;
        Ok(())
    }

    pub async fn answer(&self, allow: bool) -> Result<(), Refusal> {
        if lock(&self.state).approval.is_none() {
            return Err(Refusal::NothingToAnswer);
        }
        self.send(Command::Answer { allow }).await;
        Ok(())
    }

    pub async fn new_conversation(&self) {
        self.send(Command::NewConversation).await;
    }

    async fn send(&self, command: Command) {
        // Fails only once the background task is gone, which happens at shutdown.
        let _ = self.commands.send(command).await;
    }
}

/// The background task's side: owns the Claude Code process.
struct Worker {
    config: Config,
    chat: ChatService,
    events: Events,
    state: Arc<Mutex<State>>,
    claude: Option<Claude>,
}

struct Claude {
    // Held so that the process is killed when this is dropped.
    _child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Worker {
    async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        loop {
            tokio::select! {
                command = inbox.recv() => match command {
                    Some(Command::Say(body)) => self.say(body).await,
                    Some(Command::Answer { allow }) => self.answer(allow).await,
                    Some(Command::NewConversation) => self.new_conversation(),
                    None => break,
                },
                line = next_line(&mut self.claude) => match line {
                    Ok(Some(line)) => self.read(&line).await,
                    Ok(None) | Err(_) => self.stopped(),
                },
            }
        }
    }

    async fn say(&mut self, body: String) {
        if lock(&self.state).busy {
            return;
        }
        let session = self.session();
        if let Err(err) = self.chat.append(&session.id, Role::User, &body).await {
            return self.fail(format!("Could not save the message: {err}"));
        }
        {
            let mut state = lock(&self.state);
            state.busy = true;
            state.error = None;
        }
        self.events.chat_changed();

        if self.claude.is_none() {
            match self.spawn(&session) {
                Ok(claude) => self.claude = Some(claude),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return self.fail(format!(
                        "Claude Code is not installed: could not run `{}`.",
                        self.config.program.to_string_lossy()
                    ));
                }
                Err(err) => return self.fail(format!("Could not start Claude Code: {err}")),
            }
        }
        self.write(json!({
            "type": "user",
            "message": { "role": "user", "content": body.trim() },
        }))
        .await;
    }

    async fn answer(&mut self, allow: bool) {
        let Some(approval) = lock(&self.state).approval.take() else {
            return;
        };
        let decision = if allow {
            json!({ "behavior": "allow", "updatedInput": approval.input })
        } else {
            json!({ "behavior": "deny", "message": "The user said no." })
        };
        self.events.chat_changed();
        self.write(json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": approval.request_id,
                "response": decision,
            },
        }))
        .await;
    }

    fn new_conversation(&mut self) {
        // Dropping the process ends the old conversation's Claude Code.
        self.claude = None;
        *lock(&self.state) = State::default();
        self.events.chat_changed();
    }

    /// Handles one line of Claude Code's output.
    async fn read(&mut self, line: &str) {
        let output = match serde_json::from_str::<Output>(line) {
            Ok(output) => output,
            Err(err) => {
                warn!(%err, "unreadable line from Claude Code");
                return;
            }
        };

        match output {
            Output::StreamEvent {
                event:
                    StreamEvent::ContentBlockDelta {
                        delta: Delta::TextDelta { text },
                    },
            } => {
                lock(&self.state).draft.push_str(&text);
                self.events.chat_delta(text);
            }
            Output::Assistant { message } => {
                for block in message.content {
                    match block {
                        Block::Text { text } => {
                            lock(&self.state).draft.clear();
                            self.record(Role::Manager, &text).await;
                        }
                        Block::ToolUse { name, input } => {
                            self.record(Role::Tool, &describe(&name, &input)).await;
                        }
                        Block::Other => {}
                    }
                }
                self.events.chat_changed();
            }
            Output::ControlRequest {
                request_id,
                request: ControlRequest::CanUseTool { tool_name, input },
            } => {
                lock(&self.state).approval = Some(Approval {
                    request_id,
                    summary: describe(&tool_name, &input),
                    tool: tool_name,
                    input,
                });
                self.events.chat_changed();
            }
            Output::Result { is_error, result } => {
                {
                    let mut state = lock(&self.state);
                    state.busy = false;
                    state.draft.clear();
                    state.approval = None;
                    if is_error {
                        state.error =
                            Some(result.unwrap_or_else(|| "The manager ran into an error.".into()));
                    } else if let Some(session) = &mut state.session {
                        session.saved = true;
                    }
                }
                self.events.chat_changed();
            }
            _ => {}
        }
    }

    /// Claude Code exited or closed its output.
    fn stopped(&mut self) {
        self.claude = None;
        if lock(&self.state).busy {
            self.fail("The manager stopped unexpectedly. spoold's log may say why.".into());
        }
    }

    fn fail(&mut self, message: String) {
        error!(%message, "manager");
        self.claude = None;
        {
            let mut state = lock(&self.state);
            state.busy = false;
            state.draft.clear();
            state.approval = None;
            state.error = Some(message);
        }
        self.events.chat_changed();
    }

    async fn record(&mut self, role: Role, body: &str) {
        let session = self.session();
        match self.chat.append(&session.id, role, body).await {
            // Claude Code sometimes sends empty text; there is nothing to keep.
            Ok(_) | Err(spool_core::Error::EmptyMessage) => {}
            Err(err) => error!(%err, "could not save a manager message"),
        }
    }

    /// The current conversation, started now if there is none.
    fn session(&self) -> Session {
        lock(&self.state)
            .session
            .get_or_insert_with(|| Session {
                id: Uuid::new_v4().to_string(),
                saved: false,
            })
            .clone()
    }

    async fn write(&mut self, message: Value) {
        let Some(claude) = &mut self.claude else {
            return self.fail("The manager is not running.".into());
        };
        let line = format!("{message}\n");
        let written = async {
            claude.input.write_all(line.as_bytes()).await?;
            claude.input.flush().await
        };
        if let Err(err) = written.await {
            self.fail(format!("Could not reach the manager: {err}"));
        }
    }

    fn spawn(&self, session: &Session) -> io::Result<Claude> {
        std::fs::create_dir_all(&self.config.dir)?;
        let notes = self.config.dir.join("CLAUDE.md");
        if !notes.exists() {
            std::fs::write(&notes, NOTES)?;
        }

        let mut command = Process::new(&self.config.program);
        command
            .args(["--print", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            // Permission questions arrive on stdout and are answered on stdin.
            .args(["--permission-prompt-tool", "stdio"])
            .args(["--settings", SETTINGS])
            .args(["--append-system-prompt", PROMPT])
            .args([
                if session.saved {
                    "--resume"
                } else {
                    "--session-id"
                },
                &session.id,
            ])
            .current_dir(&self.config.dir)
            .env("SPOOL_ADDR", &self.config.spool_addr)
            .env("PATH", path_with_spool())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn()?;
        info!(session = %session.id, resumed = session.saved, "manager started");
        let input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        Ok(Claude {
            _child: child,
            input,
            output: BufReader::new(output).lines(),
        })
    }
}

/// The next line of Claude Code's output, or never if it is not running.
async fn next_line(claude: &mut Option<Claude>) -> io::Result<Option<String>> {
    match claude {
        Some(claude) => claude.output.next_line().await,
        None => std::future::pending().await,
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().expect("manager state lock poisoned")
}

/// `PATH` with this executable's folder first, so that the manager finds the `spool`
/// installed next to spoold.
fn path_with_spool() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let dirs = own_dir.into_iter().chain(std::env::split_paths(&current));
    std::env::join_paths(dirs).unwrap_or(current)
}

/// What a tool call does, in one line: the command for Bash, the input otherwise.
fn describe(tool: &str, input: &Value) -> String {
    let text = match input.get("command").and_then(Value::as_str) {
        Some(command) if tool == "Bash" => command.to_owned(),
        _ => format!("{tool} {input}"),
    };
    match text.char_indices().nth(SUMMARY_LENGTH) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn message_view(message: Message) -> MessageView {
    MessageView {
        id: message.id.0,
        role: match message.role {
            Role::User => ApiRole::User,
            Role::Manager => ApiRole::Manager,
            Role::Tool => ApiRole::Tool,
        },
        body: message.body,
        created_at: message.created_at,
    }
}

// The lines Claude Code writes. Only the parts spoold uses are described; every other
// kind of line or block lands in an `Other` variant and is ignored.

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Output {
    StreamEvent {
        event: StreamEvent,
    },
    Assistant {
        message: AssistantMessage,
    },
    ControlRequest {
        request_id: String,
        request: ControlRequest,
    },
    Result {
        is_error: bool,
        result: Option<String>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct AssistantMessage {
    content: Vec<Block>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block {
    Text {
        text: String,
    },
    ToolUse {
        name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum ControlRequest {
    CanUseTool {
        tool_name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-claude.sh");

    async fn manager_running(program: &str) -> Manager {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        let config = Config {
            program: program.into(),
            dir: dir.join("manager"),
            spool_addr: "127.0.0.1:1".into(),
        };
        Manager::start(config, ChatService::new(pool), Events::new())
            .await
            .unwrap()
    }

    /// The conversation once `done` holds, checked until it does.
    async fn eventually(manager: &Manager, done: impl Fn(&ChatView) -> bool) -> ChatView {
        for _ in 0..200 {
            let view = manager.view().await.unwrap();
            if done(&view) {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the conversation never reached the expected state");
    }

    fn transcript(view: &ChatView) -> Vec<(ApiRole, &str)> {
        view.messages
            .iter()
            .map(|message| (message.role, message.body.as_str()))
            .collect()
    }

    #[tokio::test]
    async fn a_message_gets_a_reply_and_the_tool_calls_are_kept() {
        let manager = manager_running(FAKE_CLAUDE).await;

        manager.say("what is next?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;

        assert_eq!(
            transcript(&view),
            [
                (ApiRole::User, "what is next?"),
                (ApiRole::Tool, "spool queue"),
                (ApiRole::Manager, "On it."),
            ]
        );
        assert_eq!(view.draft, "");
        assert_eq!(view.error, None);
    }

    #[tokio::test]
    async fn an_approval_waits_for_the_user_and_passes_the_answer_on() {
        let manager = manager_running(FAKE_CLAUDE).await;
        assert_eq!(manager.answer(true).await, Err(Refusal::NothingToAnswer));

        manager.say("delete the old task".into()).await.unwrap();
        let asking = eventually(&manager, |view| view.approval.is_some()).await;

        let approval = asking.approval.unwrap();
        assert_eq!(approval.tool, "Bash");
        assert_eq!(approval.summary, "spool task delete 3");
        assert!(asking.busy);
        assert_eq!(manager.say("hello?".into()).await, Err(Refusal::Busy));

        manager.answer(false).await.unwrap();
        let view = eventually(&manager, |view| !view.busy).await;

        assert_eq!(view.messages.last().unwrap().body, "Left alone.");
        assert!(view.approval.is_none());

        manager.say("delete it after all".into()).await.unwrap();
        eventually(&manager, |view| view.approval.is_some()).await;
        manager.answer(true).await.unwrap();
        let view = eventually(&manager, |view| !view.busy).await;

        assert_eq!(view.messages.last().unwrap().body, "Deleted.");
    }

    #[tokio::test]
    async fn a_new_conversation_starts_empty() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;

        manager.new_conversation().await;
        let view = eventually(&manager, |view| view.messages.is_empty()).await;

        assert!(!view.busy);
    }

    #[tokio::test]
    async fn a_crash_or_a_missing_claude_is_reported() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.say("please crash".into()).await.unwrap();
        let view = eventually(&manager, |view| view.error.is_some()).await;
        assert!(!view.busy);

        let manager = manager_running("spool-test-no-such-program").await;
        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| view.error.is_some()).await;
        assert!(view.error.unwrap().contains("not installed"));
    }

    #[tokio::test]
    async fn empty_messages_are_refused() {
        let manager = manager_running(FAKE_CLAUDE).await;

        assert_eq!(manager.say("  \n".into()).await, Err(Refusal::EmptyMessage));
    }
}
