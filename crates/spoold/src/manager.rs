//! Managers: Claude Code processes that spoold keeps running and talks to in Claude
//! Code's streaming JSON mode, one JSON document per line in each direction. There is one
//! root manager and one manager per task, each started when it is first spoken to.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use spool_api::chat::{
    ApprovalView, ChatView, CommandView, CommandsView, ContextView, ManagerStatus, MessageView,
    ModelView, Role as ApiRole, ToolCall as ApiToolCall, Unread as ApiUnread,
};
use spool_core::chat::{
    self, ChatService, ContextUsage, ManagerModel, Message, NewImage, Role, Scope, ToolCall, Unread,
};
use spool_core::items::{ItemId, ItemService};
use spool_core::requests::{Raiser, Request};
use spool_core::settings::SettingsService;
use spool_core::tasks::{Task, TaskService};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command as Process};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::events::Events;
use crate::usage::{PlanUsage, RateLimitInfo};

mod subagents;

use subagents::{Change, Subagents, TaskLine, items_ran};

const PROMPT: &str = include_str!("manager_prompt.md");
const ROOT_PROMPT: &str = include_str!("manager_prompt_root.md");
const TASK_PROMPT: &str = include_str!("manager_prompt_task.md");
const NOTES: &str = include_str!("manager_notes.md");
// `spool` runs without asking, except for deleting a task and changing a setting or a
// task's folder, which clears chats.
const SETTINGS: &str = r#"{"permissions":{"allow":["Bash(spool:*)"],"ask":["Bash(spool task delete:*)","Bash(spool settings task-dir:*)","Bash(spool task dir:*)"]}}"#;
const COMMAND_BUFFER: usize = 16;
const SUMMARY_LENGTH: usize = 300;
// A tool can return a whole file or a long log; the chat keeps the beginning.
const OUTPUT_LENGTH: usize = 20_000;
// A skill's description can run to a page; the list of commands shows a line of it.
const DESCRIPTION_LENGTH: usize = 200;
// Claude Code answers a request within a second or two of starting.
const ANSWER_TIME: Duration = Duration::from_secs(20);
// A subagent at work writes several lines a second; clients hear of them this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);
// Commands of Claude Code that are not offered: `clear` (and its other names) would start
// a conversation spoold knows nothing of, so the chat offers its own; the rest are the
// ones Claude Code 2.1 says only work in a terminal.
const HIDDEN_COMMANDS: [&str; 7] = [
    "clear",
    "reset",
    "new",
    "doctor",
    "color",
    "focus",
    "reload-plugins",
];
const CLEAR: &str = "clear";

pub struct Config {
    /// The Claude Code executable.
    pub program: OsString,
    /// The folder the root manager runs in, which holds the user's own notes for it.
    /// Managers of tasks without a folder of their own run in subfolders of it.
    pub dir: PathBuf,
    /// Where the manager's `spool` commands find this daemon.
    pub spool_addr: String,
}

/// Why a request to the manager was turned down.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    EmptyMessage,
    TooManyImages,
    Busy,
    NothingToAnswer,
    NotWorking,
    /// Claude Code could not be asked, or said no; the message says which.
    Claude(String),
}

/// Works out the folder each manager runs in. Nothing is created or checked here.
#[derive(Clone)]
pub struct Folders {
    config: Arc<Config>,
    tasks: TaskService,
    settings: SettingsService,
}

impl Folders {
    pub fn new(config: Config, tasks: TaskService, settings: SettingsService) -> Self {
        Self {
            config: Arc::new(config),
            tasks,
            settings,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Makes `dir` ready to run in. A folder of spoold's own is made when missing; one
    /// the user chose has to be there.
    pub fn prepare(&self, dir: PathBuf) -> Result<PathBuf, String> {
        if dir.starts_with(&self.config.dir) {
            std::fs::create_dir_all(&dir)
                .map_err(|err| format!("Could not prepare {}: {err}", dir.display()))?;
        } else if !dir.is_dir() {
            return Err(format!("The folder does not exist: {}", dir.display()));
        }
        Ok(dir)
    }

    pub async fn of(&self, scope: Scope) -> spool_core::Result<PathBuf> {
        match scope {
            Scope::Root => Ok(self.config.dir.clone()),
            Scope::Task(id) => {
                let task = self.tasks.find(&id.0.to_string()).await?;
                self.of_task(&task).await
            }
        }
    }

    /// The task's own folder, else the default one from the settings, else a folder
    /// spoold keeps for it.
    pub async fn of_task(&self, task: &Task) -> spool_core::Result<PathBuf> {
        if let Some(dir) = &task.dir {
            return Ok(dir.into());
        }
        Ok(match self.settings.load().await?.default_task_dir {
            Some(dir) => dir.into(),
            None => self.config.dir.join("tasks").join(task.id.0.to_string()),
        })
    }
}

/// Every manager that has been spoken to since spoold started.
#[derive(Clone)]
pub struct Managers {
    folders: Folders,
    chat: ChatService,
    items: ItemService,
    events: Events,
    usage: PlanUsage,
    // An async lock, because starting a manager reads the database while holding it.
    started: Arc<tokio::sync::Mutex<HashMap<Scope, Manager>>>,
    reports: mpsc::UnboundedSender<Report>,
}

/// How a turn that the root manager asked a task's manager for ended.
struct Report {
    from: Scope,
    outcome: String,
}

impl Managers {
    pub fn new(
        folders: Folders,
        chat: ChatService,
        items: ItemService,
        events: Events,
        usage: PlanUsage,
    ) -> Self {
        let (reports, inbox) = mpsc::unbounded_channel();
        let managers = Self {
            folders,
            chat,
            items,
            events,
            usage,
            started: Arc::default(),
            reports,
        };
        tokio::spawn(managers.clone().pass_on(inbox));
        managers
    }

    /// Hands each report to the root manager. Managers send them through a channel
    /// rather than calling each other, which keeps their background tasks apart.
    async fn pass_on(self, mut reports: mpsc::UnboundedReceiver<Report>) {
        while let Some(Report { from, outcome }) = reports.recv().await {
            match self.get(Scope::Root).await {
                // Refused only when there is nothing to say.
                Ok(root) => drop(root.hear(outcome, from).await),
                Err(err) => error!(%err, "could not report to the root manager"),
            }
        }
    }

    /// The scope's manager, started on first use.
    pub async fn get(&self, scope: Scope) -> spool_core::Result<Manager> {
        let mut started = self.started.lock().await;
        if let Some(manager) = started.get(&scope) {
            return Ok(manager.clone());
        }
        let manager = Manager::start(scope, self).await?;
        started.insert(scope, manager.clone());
        Ok(manager)
    }

    /// Tells the manager who raised `request` that the user handled it, with the user's
    /// reply if there is one. The manager's Claude Code is started for that if need be.
    /// Nobody is told about a request of the user's own.
    pub async fn handled(&self, request: &Request, reply: Option<&str>) -> spool_core::Result<()> {
        if let Raiser::Manager(scope) = request.raised_by {
            let manager = self.get(scope).await?;
            // Refused only when there is nothing to say.
            let _ = manager
                .hear_from_queue(handled_message(&request.body, reply))
                .await;
        }
        Ok(())
    }

    /// What every started manager is doing, and which chats hold something the user has
    /// not seen. Those marks are stored, so a chat may have one from before spoold
    /// started, without its manager being started.
    pub async fn statuses(&self) -> spool_core::Result<Vec<ManagerStatus>> {
        let mut unread: HashMap<_, _> = self.chat.unread().await?.into_iter().collect();
        let started = self.started.lock().await;
        let mut statuses: Vec<_> = started
            .iter()
            .map(|(scope, manager)| {
                let state = lock(&manager.state);
                ManagerStatus {
                    task_id: scope.task_id().map(|id| id.0),
                    busy: state.busy || state.subagents.any_running(),
                    asking: state.approval.is_some(),
                    items: state
                        .subagents
                        .running_items()
                        .iter()
                        .map(|id| id.0)
                        .collect(),
                    unread: unread.remove(scope).map(api_unread),
                }
            })
            .collect();
        statuses.extend(unread.into_iter().map(|(scope, unread)| ManagerStatus {
            task_id: scope.task_id().map(|id| id.0),
            busy: false,
            asking: false,
            items: Vec::new(),
            unread: Some(api_unread(unread)),
        }));
        Ok(statuses)
    }

    /// To be called when the user has the scope's chat in front of them: what was unread
    /// in it no longer is.
    pub async fn seen(&self, scope: Scope) -> spool_core::Result<()> {
        if self.chat.mark_seen(scope).await? {
            self.events.chat_changed(scope);
        }
        Ok(())
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// Has the root manager's Claude Code, started if need be, say how much of the plan
    /// is used, unless one was asked a moment ago. That reaches no model. Returns once
    /// the answer is kept; without one, what was known before still stands.
    pub async fn refresh_usage(&self) {
        if !self.usage.due() {
            return;
        }
        match self.get(Scope::Root).await {
            Ok(root) => {
                if let Err(refusal) = root.ask_usage().await {
                    warn!(?refusal, "could not ask Claude Code for the plan usage");
                }
            }
            Err(err) => error!(%err, "could not reach the root manager for the plan usage"),
        }
    }

    /// To be called when the folder the scope's manager runs in has changed. Claude Code
    /// files a conversation under the folder it ran in and cannot continue it from
    /// another one, so the manager starts over.
    pub async fn moved(&self, scope: Scope) -> spool_core::Result<()> {
        if self.chat.current_session(scope).await?.is_some() {
            self.get(scope).await?.new_conversation().await;
        } else {
            self.events.chat_changed(scope);
        }
        Ok(())
    }

    /// Forgets the scope's manager, which ends its process.
    pub async fn stop(&self, scope: Scope) {
        self.started.lock().await.remove(&scope);
    }
}

/// A handle to one manager. The process itself belongs to a background task, which this
/// handle sends commands to and which ends when the last handle is dropped.
#[derive(Clone)]
pub struct Manager {
    scope: Scope,
    commands: mpsc::Sender<Command>,
    state: Arc<Mutex<State>>,
    chat: ChatService,
    folders: Folders,
}

enum Command {
    Say {
        body: String,
        /// Attached by the user in the chat; nobody else sends any.
        images: Vec<NewImage>,
        from: Sender,
    },
    Answer {
        allow: bool,
    },
    Stop,
    NewConversation,
    /// Starts Claude Code if need be; answered once it has said what it offers.
    Wake {
        reply: Reply,
    },
    SetModel {
        model: String,
        reply: Reply,
    },
    /// Asks how much of the plan is used; answered once Claude Code has said.
    Usage {
        reply: Reply,
    },
}

/// Who a message to a manager comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
    /// The user, typing in the chat.
    User,
    Manager(Scope),
    /// The user, by handling a request of this manager's in the queue.
    Queue,
}

/// Where the background task says how a command went, for the route that waits to know.
/// A channel for a single value: unlike `Command`s, the answer goes to one caller.
type Reply = oneshot::Sender<Result<(), String>>;

/// A request Claude Code has yet to answer.
enum Pending {
    Offer,
    /// The settings in force, which name the model the next reply will come from.
    Settings,
    /// How full the conversation's context is.
    Context,
    Model {
        model: String,
        /// Absent when spoold asks again for the model the user chose earlier.
        reply: Option<Reply>,
    },
    /// How much of the plan is used.
    Usage {
        /// Absent when no route waits for the answer.
        reply: Option<Reply>,
    },
}

/// What the routes and the background task both need to see.
#[derive(Default)]
struct State {
    session: Option<Session>,
    busy: bool,
    /// Whether the user asked to stop the reply being worked on.
    stopping: bool,
    draft: String,
    approval: Option<Approval>,
    error: Option<String>,
    /// The model Claude Code last said it is running on, kept across restarts of spoold;
    /// unknown for a manager whose Claude Code never ran.
    model: Option<String>,
    /// How full the conversation's context is, as Claude Code last counted it, kept across
    /// restarts of spoold; unknown until the manager has replied in it.
    context: Option<ContextUsage>,
    /// The commands and models of this session; unknown until Claude Code has started.
    offer: Option<Offer>,
    /// The commands Claude Code says only work in a terminal.
    terminal_only: Vec<String>,
    subagents: Subagents,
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
    /// Picks up the scope's last conversation and starts the background task. Claude Code
    /// itself is only started when the first message is sent.
    async fn start(scope: Scope, managers: &Managers) -> spool_core::Result<Self> {
        let Managers {
            folders,
            chat,
            items,
            events,
            usage,
            reports,
            ..
        } = managers.clone();
        let session = chat.current_session(scope).await?.map(|session| Session {
            id: session.id,
            saved: session.has_replies,
        });
        let context = match &session {
            Some(session) => chat.context(&session.id).await?,
            None => None,
        };
        let ManagerModel { chosen, reported } = chat.model(scope).await?;
        let state = Arc::new(Mutex::new(State {
            session,
            model: reported,
            context,
            ..State::default()
        }));
        let (commands, inbox) = mpsc::channel(COMMAND_BUFFER);

        let worker = Worker {
            scope,
            folders: folders.clone(),
            chat: chat.clone(),
            items,
            events,
            usage,
            state: Arc::clone(&state),
            claude: None,
            reports,
            waiting: VecDeque::new(),
            reporting: false,
            progress_due: None,
            pending: HashMap::new(),
            waking: Vec::new(),
            chosen_model: chosen,
            replied: false,
        };
        tokio::spawn(worker.run(inbox));

        Ok(Self {
            scope,
            commands,
            state,
            chat,
            folders,
        })
    }

    pub async fn view(&self) -> spool_core::Result<ChatView> {
        // The lock is released before the database is read.
        let session = lock(&self.state).session.clone();
        let messages = match session {
            Some(session) => self.chat.history(&session.id).await?,
            None => Vec::new(),
        };
        let dir = self.folders.of(self.scope).await?;

        let state = lock(&self.state);
        Ok(ChatView {
            dir: dir.to_string_lossy().into_owned(),
            messages: messages.into_iter().map(message_view).collect(),
            busy: state.busy,
            draft: state.draft.clone(),
            approval: state.approval.as_ref().map(|approval| ApprovalView {
                tool: ApiToolCall {
                    name: approval.tool.clone(),
                    input: approval.input.clone(),
                    output: None,
                    failed: false,
                },
                summary: approval.summary.clone(),
            }),
            error: state.error.clone(),
            model: state.model.clone(),
            context: state
                .context
                .map(|ContextUsage { tokens, window }| ContextView { tokens, window }),
            subagents: state.subagents.views(Utc::now()),
        })
    }

    pub async fn say(&self, body: String) -> Result<(), Refusal> {
        self.say_with(body, Vec::new()).await
    }

    /// What the user said, with the images attached to it, which may stand without text.
    pub async fn say_with(&self, body: String, images: Vec<NewImage>) -> Result<(), Refusal> {
        if body.trim().is_empty() && images.is_empty() {
            return Err(Refusal::EmptyMessage);
        }
        if images.len() > chat::MAX_IMAGES {
            return Err(Refusal::TooManyImages);
        }
        if lock(&self.state).busy {
            return Err(Refusal::Busy);
        }
        let from = Sender::User;
        self.send(Command::Say { body, images, from }).await;
        Ok(())
    }

    /// Passes on what another manager said. Unlike what the user types, it waits when
    /// this manager is busy.
    pub async fn hear(&self, body: String, from: Scope) -> Result<(), Refusal> {
        self.deliver(body, Sender::Manager(from)).await
    }

    /// Passes on that the user handled a request this manager raised. It waits when this
    /// manager is busy, and no report of the turn it starts goes to the root manager.
    pub async fn hear_from_queue(&self, body: String) -> Result<(), Refusal> {
        self.deliver(body, Sender::Queue).await
    }

    async fn deliver(&self, body: String, from: Sender) -> Result<(), Refusal> {
        if body.trim().is_empty() {
            return Err(Refusal::EmptyMessage);
        }
        let images = Vec::new();
        self.send(Command::Say { body, images, from }).await;
        Ok(())
    }

    pub async fn answer(&self, allow: bool) -> Result<(), Refusal> {
        if lock(&self.state).approval.is_none() {
            return Err(Refusal::NothingToAnswer);
        }
        self.send(Command::Answer { allow }).await;
        Ok(())
    }

    /// Interrupts the reply being worked on.
    pub async fn stop(&self) -> Result<(), Refusal> {
        if !lock(&self.state).busy {
            return Err(Refusal::NotWorking);
        }
        self.send(Command::Stop).await;
        Ok(())
    }

    pub async fn new_conversation(&self) {
        self.send(Command::NewConversation).await;
    }

    /// The slash commands and the models of this manager's Claude Code, which is started
    /// to be asked. That alone sends nothing to a model.
    pub async fn commands(&self) -> Result<CommandsView, Refusal> {
        if lock(&self.state).offer.is_none() {
            let (reply, answer) = oneshot::channel();
            self.send(Command::Wake { reply }).await;
            answered(answer).await?;
        }
        let state = lock(&self.state);
        let offer = state.offer.as_ref().ok_or_else(|| {
            Refusal::Claude("The conversation was cleared in the meantime.".into())
        })?;
        Ok(commands_view(offer, &state.terminal_only))
    }

    /// Changes the model the manager runs on, once Claude Code has agreed to it.
    pub async fn set_model(&self, model: String) -> Result<(), Refusal> {
        if lock(&self.state).busy {
            return Err(Refusal::Busy);
        }
        let (reply, answer) = oneshot::channel();
        self.send(Command::SetModel { model, reply }).await;
        answered(answer).await
    }

    async fn ask_usage(&self) -> Result<(), Refusal> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::Usage { reply }).await;
        answered(answer).await
    }

    async fn send(&self, command: Command) {
        // Fails only once the background task is gone, which happens at shutdown.
        let _ = self.commands.send(command).await;
    }
}

/// Waits for the background task's answer to a command.
async fn answered(answer: oneshot::Receiver<Result<(), String>>) -> Result<(), Refusal> {
    let outcome = match tokio::time::timeout(ANSWER_TIME, answer).await {
        Ok(Ok(outcome)) => outcome,
        // The background task dropped its end without answering.
        Ok(Err(_)) => Err("The manager stopped before it answered.".into()),
        Err(_) => Err("Claude Code did not answer.".into()),
    };
    outcome.map_err(Refusal::Claude)
}

/// The background task's side: owns the Claude Code process.
struct Worker {
    scope: Scope,
    folders: Folders,
    chat: ChatService,
    items: ItemService,
    events: Events,
    usage: PlanUsage,
    state: Arc<Mutex<State>>,
    claude: Option<Claude>,
    reports: mpsc::UnboundedSender<Report>,
    /// What other managers and the queue said while this one was busy, and who said it.
    waiting: VecDeque<(String, Sender)>,
    /// Whether the turn being worked on was asked for by the root manager, which is
    /// then told how it ended.
    reporting: bool,
    /// When clients are next told what the subagents did, if they did anything since
    /// the last time.
    progress_due: Option<Instant>,
    /// The requests Claude Code has yet to answer, by request id.
    pending: HashMap<String, Pending>,
    /// Who waits to hear that Claude Code has said what it offers.
    waking: Vec<Reply>,
    /// The model the user chose, asked for again each time Claude Code is started,
    /// since it only holds for the process it was set in. Stored with `State::model`.
    chosen_model: Option<String>,
    /// Whether a model has answered this Claude Code process. Until then Claude Code
    /// names the model's whole window as the context's limit, not the one it keeps the
    /// conversation within (seen with 2.1.337: 1 000 000 tokens, then 400 000).
    replied: bool,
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
                    Some(Command::Say { body, images, from }) => {
                        self.say(body, images, from).await
                    }
                    Some(Command::Answer { allow }) => self.answer(allow).await,
                    Some(Command::Stop) => self.stop().await,
                    Some(Command::NewConversation) => self.new_conversation().await,
                    Some(Command::Wake { reply }) => self.wake_for(reply).await,
                    Some(Command::SetModel { model, reply }) => self.set_model(model, reply).await,
                    Some(Command::Usage { reply }) => self.ask_usage_for(reply).await,
                    None => break,
                },
                line = next_line(&mut self.claude) => match line {
                    Ok(Some(line)) => self.read(&line).await,
                    Ok(None) | Err(_) => self.stopped().await,
                },
                () = due(self.progress_due) => self.changed(),
            }
            while !lock(&self.state).busy
                && let Some((body, from)) = self.waiting.pop_front()
            {
                self.say(body, Vec::new(), from).await;
            }
        }
    }

    async fn say(&mut self, body: String, images: Vec<NewImage>, from: Sender) {
        if lock(&self.state).busy {
            // What the user types is refused before it gets here; this one lost a race.
            if from != Sender::User {
                self.waiting.push_back((body, from));
            }
            return;
        }
        self.reporting = from == Sender::Manager(Scope::Root);
        let saved = async {
            let session = self.session().await?;
            let chat = &self.chat;
            match from {
                Sender::User => chat.append_user(&session.id, &body, &images).await?,
                Sender::Manager(from) => chat.append_peer(&session.id, from, &body).await?,
                Sender::Queue => chat.append_from_queue(&session.id, &body).await?,
            };
            Ok::<_, spool_core::Error>(session)
        };
        let session = match saved.await {
            Ok(session) => session,
            Err(err) => {
                return self
                    .fail(format!("Could not save the message: {err}"))
                    .await;
            }
        };
        {
            let mut state = lock(&self.state);
            state.busy = true;
            state.error = None;
            state.subagents.forget_ended();
        }
        self.changed();

        if let Err(message) = self.wake(&session).await {
            return self.fail(message).await;
        }
        let text = match from {
            Sender::Manager(from) => {
                format!("[From {}]\n{}", self.name_of(from).await, body.trim())
            }
            Sender::User | Sender::Queue => body.trim().to_owned(),
        };
        self.write(json!({
            "type": "user",
            "message": { "role": "user", "content": content(text, &images) },
        }))
        .await;
    }

    /// How a manager is named to another one.
    async fn name_of(&self, scope: Scope) -> String {
        match scope {
            Scope::Root => "the main manager".into(),
            Scope::Task(id) => match self.folders.tasks.find(&id.0.to_string()).await {
                Ok(task) => format!("the manager of {}", task_name(&task)),
                Err(_) => format!("the manager of task #{}", id.0),
            },
        }
    }

    /// Tells the root manager how the turn it asked for ended.
    fn report(&mut self, outcome: String) {
        if std::mem::take(&mut self.reporting) {
            let from = self.scope;
            // Fails only at shutdown.
            let _ = self.reports.send(Report { from, outcome });
        }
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
        self.changed();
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

    /// Asks Claude Code to abandon the turn. It answers with a result line, as at the
    /// end of any turn, and stays ready for the next message.
    async fn stop(&mut self) {
        {
            let mut state = lock(&self.state);
            if !state.busy || state.stopping {
                return;
            }
            state.stopping = true;
            state.approval = None;
        }
        self.changed();
        self.write(json!({
            "type": "control_request",
            "request_id": Uuid::new_v4().to_string(),
            "request": { "subtype": "interrupt" },
        }))
        .await;
    }

    /// Starts Claude Code if it is not running, and asks it what it offers and which
    /// model it runs on. None of that reaches a model.
    async fn wake(&mut self, session: &Session) -> Result<(), String> {
        if self.claude.is_some() {
            return Ok(());
        }
        self.claude = Some(self.spawn(session).await?);
        self.request(json!({ "subtype": "initialize" }), Pending::Offer)
            .await;
        if let Some(model) = self.chosen_model.clone() {
            self.request_model(model, None).await;
        }
        // Asked last: requests are answered in order, so this tells the chosen model.
        self.request(json!({ "subtype": "get_settings" }), Pending::Settings)
            .await;
        self.ask_usage().await;
        Ok(())
    }

    /// As `wake`, for the current conversation.
    async fn awake(&mut self) -> Result<(), String> {
        let session = self
            .session()
            .await
            .map_err(|err| format!("Could not start a conversation: {err}"))?;
        self.wake(&session).await
    }

    async fn wake_for(&mut self, reply: Reply) {
        if lock(&self.state).offer.is_some() {
            let _ = reply.send(Ok(()));
            return;
        }
        match self.awake().await {
            Ok(()) => self.waking.push(reply),
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    async fn set_model(&mut self, model: String, reply: Reply) {
        if lock(&self.state).busy {
            return drop(reply.send(Err("The manager is still working.".into())));
        }
        match self.awake().await {
            Ok(()) => self.request_model(model, Some(reply)).await,
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    async fn request_model(&mut self, model: String, reply: Option<Reply>) {
        let request = json!({ "subtype": "set_model", "model": model });
        self.request(request, Pending::Model { model, reply }).await;
    }

    /// Asks Claude Code for something it answers with a `control_response` line.
    async fn request(&mut self, request: Value, pending: Pending) {
        let request_id = Uuid::new_v4().to_string();
        self.pending.insert(request_id.clone(), pending);
        self.write(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": request,
        }))
        .await;
    }

    /// Handles Claude Code's answer to one of spoold's requests.
    async fn answered(&mut self, answer: Answer) {
        let refused = answer.error;
        match self.pending.remove(&answer.request_id) {
            // A Claude Code that cannot say leaves the model to the first turn.
            Some(Pending::Settings) => {
                if let Some(model) = answer.response["applied"]["model"].as_str() {
                    self.runs_on(model.to_owned()).await;
                }
            }
            // A Claude Code that cannot count leaves the chat without a figure.
            Some(Pending::Context) => {
                if let Ok(counted) = serde_json::from_value::<ContextAnswer>(answer.response)
                    && counted.max_tokens > 0
                {
                    self.counted(ContextUsage {
                        tokens: counted.total_tokens,
                        window: counted.max_tokens,
                    })
                    .await;
                }
            }
            Some(Pending::Offer) => {
                let outcome = match refused {
                    Some(error) => Err(error),
                    None => serde_json::from_value::<Offer>(answer.response)
                        .map(|offer| lock(&self.state).offer = Some(offer))
                        .map_err(|err| format!("Could not read what Claude Code offers: {err}")),
                };
                for reply in self.waking.drain(..) {
                    let _ = reply.send(outcome.clone());
                }
            }
            Some(Pending::Model { model, reply }) => {
                let outcome = match refused {
                    Some(error) => Err(error),
                    None => {
                        self.chosen_model = Some(model);
                        // Claude Code answers with the full name of the model.
                        if let Some(name) = answer.response["model"].as_str() {
                            lock(&self.state).model = Some(name.to_owned());
                        }
                        self.keep_model().await;
                        self.changed();
                        Ok(())
                    }
                };
                match reply {
                    Some(reply) => drop(reply.send(outcome)),
                    None => {
                        if let Err(error) = outcome {
                            warn!(%error, "the chosen model could not be set again");
                        }
                    }
                }
            }
            // A Claude Code that cannot say leaves the board without figures.
            Some(Pending::Usage { reply }) => {
                let outcome = match refused {
                    Some(error) => Err(error),
                    None => {
                        self.usage.answered(answer.response).await;
                        Ok(())
                    }
                };
                if let Some(reply) = reply {
                    let _ = reply.send(outcome);
                }
            }
            // The answer to an interrupt, which the result line already tells.
            None => {}
        }
    }

    /// Notes the model Claude Code says it runs on, when that is news.
    async fn runs_on(&mut self, model: String) {
        {
            let mut state = lock(&self.state);
            if state.model.as_deref() == Some(model.as_str()) {
                return;
            }
            state.model = Some(model);
        }
        self.keep_model().await;
        self.changed();
    }

    /// Stores what the manager runs on, to show it and ask for it again after a restart.
    async fn keep_model(&self) {
        let model = ManagerModel {
            chosen: self.chosen_model.clone(),
            reported: lock(&self.state).model.clone(),
        };
        if let Err(err) = self.chat.save_model(self.scope, &model).await {
            error!(%err, "could not save the manager's model");
        }
    }

    /// Asks Claude Code how full the conversation's context is. It answers at once, also
    /// during a turn, from what the model last reported: no model is reached.
    async fn ask_context(&mut self) {
        let request = json!({ "subtype": "get_context_usage", "detail": "summary" });
        self.request(request, Pending::Context).await;
    }

    /// Notes how full Claude Code says the context is, when that is news.
    async fn counted(&mut self, context: ContextUsage) {
        let session = {
            let state = lock(&self.state);
            if state.context == Some(context) {
                return;
            }
            let Some(session) = state.session.clone() else {
                return;
            };
            session
        };
        // Stored before it is shown, so that what is shown is never ahead of what a
        // restart would find.
        if let Err(err) = self.chat.save_context(&session.id, context).await {
            error!(%err, "could not save the size of the context");
        }
        lock(&self.state).context = Some(context);
        self.changed();
    }

    /// Asks Claude Code how much of the user's plan is used, unless a manager just did:
    /// the answer is the same for all of them.
    async fn ask_usage(&mut self) {
        if self.usage.due() {
            let pending = Pending::Usage { reply: None };
            self.request(PlanUsage::request(), pending).await;
        }
    }

    /// As `ask_usage`, for a route that waits for the answer and has checked that it is
    /// time to ask. Starts Claude Code if it is not running.
    async fn ask_usage_for(&mut self, reply: Reply) {
        match self.awake().await {
            Ok(()) => {
                let pending = Pending::Usage { reply: Some(reply) };
                self.request(PlanUsage::request(), pending).await;
            }
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    /// Lets go of Claude Code, which ends its process and with it its subagents, and of
    /// what it was asked.
    fn end(&mut self) {
        self.claude = None;
        self.replied = false;
        lock(&self.state).subagents.stop_all(Utc::now());
        self.pending.clear();
        self.waking.clear();
    }

    async fn new_conversation(&mut self) {
        self.end();
        // What the user answered in the queue is not lost with the conversation: it is
        // told to the new one.
        self.waiting.retain(|(_, from)| *from == Sender::Queue);
        {
            let mut state = lock(&self.state);
            // The model is the manager's, not the conversation's: the next one runs on it.
            let model = state.model.take();
            *state = State {
                model,
                ..State::default()
            };
        }
        self.report("My conversation was cleared before I finished.".into());
        // Recorded now, so that it stays the current conversation across a restart.
        if let Err(err) = self.session().await {
            return self
                .fail(format!("Could not start a new conversation: {err}"))
                .await;
        }
        self.changed();
    }

    fn changed(&mut self) {
        self.progress_due = None;
        self.events.chat_changed(self.scope);
    }

    /// Tells clients what the subagents did: at once when one started or ended, else
    /// together with whatever else they do in the next moment.
    fn subagents_changed(&mut self, change: Change) {
        match change {
            Change::None => {}
            Change::Progress => {
                self.progress_due
                    .get_or_insert_with(|| Instant::now() + PROGRESS_INTERVAL);
            }
            Change::Status => self.changed(),
        }
    }

    /// The first of the items named by a subagent that it can be linked to: one that
    /// exists and belongs to this manager's task. The root manager has no task.
    async fn own_item(&self, named: impl IntoIterator<Item = i64>) -> Option<ItemId> {
        let task = self.scope.task_id()?;
        for id in named {
            match self.items.get(ItemId(id)).await {
                Ok(item) if item.task_id == Some(task) => return Some(item.id),
                Ok(_) | Err(spool_core::Error::ItemNotFound(_)) => {}
                Err(err) => warn!(%err, "could not look up a subagent's item"),
            }
        }
        None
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
                self.events.chat_delta(self.scope, text);
            }
            Output::System {
                model,
                commands,
                terminal_slash_commands,
                task,
            } => {
                if let Some(task) = task {
                    // Looked up before the lock is taken, which cannot be held while waiting.
                    let item = self.own_item(task.described_item()).await;
                    let change = lock(&self.state)
                        .subagents
                        .task_line(task, item, Utc::now());
                    self.subagents_changed(change);
                }
                {
                    let mut state = lock(&self.state);
                    if let Some(names) = terminal_slash_commands {
                        state.terminal_only = names;
                    }
                    if let (Some(commands), Some(offer)) = (commands, &mut state.offer) {
                        offer.commands = commands;
                    }
                }
                if let Some(model) = model {
                    self.runs_on(model).await;
                }
            }
            Output::ControlResponse { response } => self.answered(response).await,
            Output::RateLimitEvent { rate_limit_info } => self.usage.noticed(rate_limit_info).await,
            // What a subagent writes is not part of the manager's conversation.
            Output::Assistant {
                message,
                parent_tool_use_id: Some(parent),
            } => {
                let item = self.own_item(items_ran(&message.content)).await;
                let change = lock(&self.state)
                    .subagents
                    .said(&parent, message.content, item);
                self.subagents_changed(change);
            }
            Output::User {
                message,
                parent_tool_use_id: Some(parent),
            } => {
                let results = tool_results(&message.content);
                let change = lock(&self.state).subagents.returned(&parent, results);
                self.subagents_changed(change);
            }
            Output::Assistant {
                message,
                parent_tool_use_id: None,
            } => {
                if let Some(model) = message.model.filter(|model| !model.starts_with('<')) {
                    self.runs_on(model).await;
                    self.replied = true;
                    // One question at a time is enough: the turn's end asks again.
                    if !self.pending.values().any(|p| matches!(p, Pending::Context)) {
                        self.ask_context().await;
                    }
                }
                for block in message.content {
                    match block {
                        Block::Text { text } => {
                            lock(&self.state).draft.clear();
                            self.record(Role::Manager, &text).await;
                        }
                        Block::ToolUse { id, name, input } => {
                            self.record_tool(&id, &name, &input).await;
                        }
                        Block::Other => {}
                    }
                }
                self.changed();
            }
            Output::User {
                message,
                parent_tool_use_id: None,
            } => {
                let results = tool_results(&message.content);
                if results.is_empty() {
                    return;
                }
                let Some(session) = lock(&self.state).session.clone() else {
                    return;
                };
                for result in results {
                    let saved = self
                        .chat
                        .set_tool_output(&session.id, &result.id, &result.output, result.failed)
                        .await;
                    if let Err(err) = saved {
                        error!(%err, "could not save a tool's output");
                    }
                }
                self.changed();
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
                self.changed();
            }
            Output::Result { is_error, result } => {
                // A turn the user stopped ends as an error, which it is not to them.
                let stopped = std::mem::take(&mut lock(&self.state).stopping);
                // Stopping was the user's own doing, so it leaves nothing to tell them.
                // Marked before the manager shows as idle, so that whoever sees it idle
                // sees the mark too.
                if !stopped {
                    let unread = if is_error {
                        Unread::Failed
                    } else {
                        Unread::Finished
                    };
                    self.mark(unread).await;
                }
                let outcome = {
                    let mut state = lock(&self.state);
                    state.busy = false;
                    state.draft.clear();
                    state.approval = None;
                    // Claude Code stops them with the turn and says so; this is for one
                    // that would not.
                    if stopped {
                        state.subagents.stop_all(Utc::now());
                    }
                    // Either way Claude Code has the conversation on file by now.
                    if (!is_error || stopped)
                        && let Some(session) = &mut state.session
                    {
                        session.saved = true;
                    }
                    if stopped {
                        "The user stopped me before I finished.".into()
                    } else if is_error {
                        let error =
                            result.unwrap_or_else(|| "The manager ran into an error.".into());
                        state.error = Some(error.clone());
                        format!("I ran into an error: {error}")
                    } else {
                        result
                            .filter(|reply| !reply.trim().is_empty())
                            .unwrap_or_else(|| "Finished, with nothing to add.".into())
                    }
                };
                self.changed();
                self.report(outcome);
                if self.replied {
                    self.ask_context().await;
                }
                self.ask_usage().await;
            }
            _ => {}
        }
    }

    /// Claude Code exited or closed its output.
    async fn stopped(&mut self) {
        self.end();
        if lock(&self.state).busy {
            self.fail("The manager stopped unexpectedly. spoold's log may say why.".into())
                .await;
        } else {
            self.changed();
        }
    }

    async fn fail(&mut self, message: String) {
        error!(%message, "manager");
        self.mark(Unread::Failed).await;
        self.end();
        {
            let mut state = lock(&self.state);
            state.busy = false;
            state.stopping = false;
            state.draft.clear();
            state.approval = None;
            state.error = Some(message.clone());
        }
        self.changed();
        self.report(format!("I ran into an error: {message}"));
    }

    /// Leaves a mark on the conversation for the user, who may not be reading it. The
    /// app clears it when they are.
    async fn mark(&self, unread: Unread) {
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        if let Err(err) = self.chat.mark_unread(&session.id, unread).await {
            error!(%err, "could not mark a conversation as unread");
        }
    }

    async fn record(&mut self, role: Role, body: &str) {
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        match self.chat.append(&session.id, role, body).await {
            // Claude Code sometimes sends empty text; there is nothing to keep.
            Ok(_) | Err(spool_core::Error::EmptyMessage) => {}
            Err(err) => error!(%err, "could not save a manager message"),
        }
    }

    async fn record_tool(&mut self, id: &str, name: &str, input: &Value) {
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        let call = ToolCall {
            id,
            name,
            input: &input.to_string(),
            summary: &describe(name, input),
        };
        if let Err(err) = self.chat.append_tool(&session.id, call).await {
            error!(%err, "could not save a manager tool call");
        }
    }

    /// The current conversation, started now if there is none.
    async fn session(&self) -> spool_core::Result<Session> {
        if let Some(session) = lock(&self.state).session.clone() {
            return Ok(session);
        }
        let id = Uuid::new_v4().to_string();
        self.chat.start_session(self.scope, &id).await?;
        let session = Session { id, saved: false };
        lock(&self.state).session = Some(session.clone());
        Ok(session)
    }

    async fn write(&mut self, message: Value) {
        let Some(claude) = &mut self.claude else {
            return self.fail("The manager is not running.".into()).await;
        };
        let line = format!("{message}\n");
        let written = async {
            claude.input.write_all(line.as_bytes()).await?;
            claude.input.flush().await
        };
        if let Err(err) = written.await {
            self.fail(format!("Could not reach the manager: {err}"))
                .await;
        }
    }

    /// Starts Claude Code for this manager, or says why it could not.
    async fn spawn(&self, session: &Session) -> Result<Claude, String> {
        let (dir, prompt) = match self.scope {
            Scope::Root => (self.root_dir()?, format!("{PROMPT}\n{ROOT_PROMPT}")),
            Scope::Task(id) => {
                let unreadable = |err| format!("Could not read the task: {err}");
                let tasks = &self.folders.tasks;
                let task = tasks.find(&id.0.to_string()).await.map_err(unreadable)?;
                let dir = self.folders.of_task(&task).await.map_err(unreadable)?;
                (self.folders.prepare(dir)?, task_prompt(&task))
            }
        };

        self.launch(session, &dir, &prompt)
            .map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => format!(
                    "Claude Code is not installed: could not run `{}`.",
                    self.folders.config.program.to_string_lossy()
                ),
                _ => format!("Could not start Claude Code: {err}"),
            })
    }

    /// The root manager's folder, with the user's notes file created on first use.
    fn root_dir(&self) -> Result<PathBuf, String> {
        let dir = self.folders.config.dir.clone();
        let prepared = std::fs::create_dir_all(&dir).and_then(|()| {
            let notes = dir.join("CLAUDE.md");
            if notes.exists() {
                Ok(())
            } else {
                std::fs::write(notes, NOTES)
            }
        });
        match prepared {
            Ok(()) => Ok(dir),
            Err(err) => Err(format!("Could not prepare {}: {err}", dir.display())),
        }
    }

    fn launch(&self, session: &Session, dir: &Path, prompt: &str) -> io::Result<Claude> {
        let config = &self.folders.config;
        let mut command = Process::new(&config.program);
        command
            .args(["--print", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            // Permission questions arrive on stdout and are answered on stdin.
            .args(["--permission-prompt-tool", "stdio"])
            // Auto mode: Claude Code runs what it judges safe and asks about the rest.
            .args(["--permission-mode", "auto"])
            .args(["--settings", SETTINGS])
            .args(["--append-system-prompt", prompt])
            .args([
                if session.saved {
                    "--resume"
                } else {
                    "--session-id"
                },
                &session.id,
            ])
            .current_dir(dir)
            .env("SPOOL_ADDR", &config.spool_addr)
            // Lets `spool` tell the root manager from the others.
            .env(
                "SPOOL_MANAGER",
                match self.scope {
                    Scope::Root => "root".to_owned(),
                    Scope::Task(id) => id.0.to_string(),
                },
            )
            .env("PATH", path_with_spool())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn()?;
        info!(scope = ?self.scope, session = %session.id, resumed = session.saved, dir = %dir.display(), "manager started");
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

/// Completes at `time`, or never if there is none.
async fn due(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().expect("manager state lock poisoned")
}

/// `PATH` with this executable's folder first, so that the manager finds the `spool`
/// installed next to spoold.
pub fn path_with_spool() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let dirs = own_dir.into_iter().chain(std::env::split_paths(&current));
    std::env::join_paths(dirs).unwrap_or(current)
}

/// The content of a `user` line for Claude Code: plain text, or a list of blocks when
/// there are images, with the text first unless it is empty.
fn content(text: String, images: &[NewImage]) -> Value {
    if images.is_empty() {
        return Value::String(text);
    }
    let text = (!text.is_empty()).then(|| json!({ "type": "text", "text": text }));
    let images = images.iter().map(|image| {
        json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.media_type().mime(),
                "data": BASE64_STANDARD.encode(image.data()),
            },
        })
    });
    text.into_iter().chain(images).collect()
}

/// What a manager reads when the user has handled a request of its own. Its instructions
/// tell it to expect these words.
fn handled_message(request: &str, reply: Option<&str>) -> String {
    match reply.map(str::trim).filter(|reply| !reply.is_empty()) {
        Some(reply) => format!("Queue item \"{request}\" handled by the user with note: {reply}"),
        None => format!("Queue item \"{request}\" handled by the user"),
    }
}

fn task_name(task: &Task) -> String {
    match &task.reference {
        Some(reference) => format!("{reference} ({})", task.title),
        None => format!("#{} ({})", task.id.0, task.title),
    }
}

fn task_prompt(task: &Task) -> String {
    let role = TASK_PROMPT
        .replace("{task}", &task_name(task))
        .replace("{id}", &task.id.0.to_string());
    format!("{PROMPT}\n{role}")
}

/// What a tool call does, in one line: the command for Bash, the input otherwise.
fn describe(tool: &str, input: &Value) -> String {
    let text = match input.get("command").and_then(Value::as_str) {
        Some(command) if tool == "Bash" => command.to_owned(),
        _ => format!("{tool} {input}"),
    };
    shortened(text, SUMMARY_LENGTH)
}

struct ToolResult {
    id: String,
    output: String,
    failed: bool,
}

/// The tool results in the content of a `user` line, which is how Claude Code reports
/// what its tools returned. The content is text or a list of blocks, of which only the
/// `tool_result` ones matter here; a result's own content is again text or text blocks.
fn tool_results(content: &Value) -> Vec<ToolResult> {
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    blocks
        .iter()
        .filter(|block| block["type"] == "tool_result")
        .filter_map(|block| {
            let output = match &block["content"] {
                Value::String(text) => text.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            Some(ToolResult {
                id: block["tool_use_id"].as_str()?.to_owned(),
                output: shortened(output, OUTPUT_LENGTH),
                failed: block["is_error"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// `text` cut to at most `length` characters, with a mark where it was cut.
fn shortened(text: String, length: usize) -> String {
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// What the chat offers of `offer`: Claude Code's commands that work in a chat, and
/// spoold's own way to clear the conversation.
fn commands_view(offer: &Offer, terminal_only: &[String]) -> CommandsView {
    let hidden = |name: &str| {
        // Two underscores mark the commands Claude Code keeps for its own use.
        name.starts_with("__")
            || HIDDEN_COMMANDS.contains(&name)
            || terminal_only.iter().any(|other| other == name)
    };
    let clear = CommandView {
        name: CLEAR.into(),
        description: "Start a new conversation: the manager starts over with no memory of this one"
            .into(),
        argument_hint: String::new(),
        choices: Vec::new(),
    };
    let offered = offer
        .commands
        .iter()
        .filter(|command| !hidden(&command.name))
        .map(|command| CommandView {
            name: command.name.clone(),
            description: shortened(
                command
                    .menu_description
                    .clone()
                    .unwrap_or_else(|| command.description.clone()),
                DESCRIPTION_LENGTH,
            ),
            choices: choices(&command.argument_hint),
            argument_hint: command.argument_hint.clone(),
        });
    CommandsView {
        commands: offered.chain([clear]).collect(),
        models: offer
            .models
            .iter()
            .map(|model| ModelView {
                value: model.value.clone(),
                name: model
                    .display_name
                    .clone()
                    .unwrap_or_else(|| model.value.clone()),
                description: model.description.clone().unwrap_or_default(),
                resolved: model.resolved_model.clone(),
            })
            .collect(),
    }
}

/// The arguments to pick from when a hint is nothing but a list of them, as in
/// `[on|off]`; none for any other hint, such as `<model>` or `[auto|<tokens>]`.
fn choices(hint: &str) -> Vec<String> {
    let hint = hint.trim();
    let list = hint
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .or_else(|| {
            hint.strip_prefix('<')
                .and_then(|rest| rest.strip_suffix('>'))
        })
        .unwrap_or(hint);
    let options: Vec<&str> = list.split('|').map(str::trim).collect();
    let plain = |option: &&str| {
        !option.is_empty()
            && option
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if options.len() > 1 && options.iter().all(plain) {
        options.into_iter().map(str::to_owned).collect()
    } else {
        Vec::new()
    }
}

fn api_unread(unread: Unread) -> ApiUnread {
    match unread {
        Unread::Finished => ApiUnread::Finished,
        Unread::Failed => ApiUnread::Failed,
    }
}

fn message_view(message: Message) -> MessageView {
    let output = message.tool_output;
    MessageView {
        id: message.id.0,
        role: match message.role {
            Role::User if message.from_queue => ApiRole::Queue,
            Role::User => ApiRole::User,
            Role::Manager => ApiRole::Manager,
            Role::Tool => ApiRole::Tool,
            Role::Peer => ApiRole::Peer,
        },
        from_task: message.from_task_id.map(|id| id.0),
        images: message.images.iter().map(|id| id.0).collect(),
        body: message.body,
        // A tool message whose input cannot be read is shown by its body alone.
        tool: message
            .tool_name
            .zip(message.tool_input)
            .and_then(|(name, input)| {
                let input = serde_json::from_str(&input).ok()?;
                Some(ApiToolCall {
                    name,
                    input,
                    output,
                    failed: message.tool_failed,
                })
            }),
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
    // Written at the start of every turn, naming the model and the commands that only
    // work in a terminal, and for other notices, one of which lists the commands again
    // when they have changed.
    System {
        model: Option<String>,
        commands: Option<Vec<SlashCommand>>,
        terminal_slash_commands: Option<Vec<String>>,
        // Absent on a line without a subtype.
        #[serde(flatten)]
        task: Option<TaskLine>,
    },
    // The answer to a request of spoold's.
    ControlResponse {
        response: Answer,
    },
    Assistant {
        message: AssistantMessage,
        parent_tool_use_id: Option<String>,
    },
    User {
        message: UserMessage,
        parent_tool_use_id: Option<String>,
    },
    ControlRequest {
        request_id: String,
        request: ControlRequest,
    },
    Result {
        is_error: bool,
        result: Option<String>,
    },
    // Written during a turn when what Claude Code knows of the plan's limits changed.
    RateLimitEvent {
        rate_limit_info: RateLimitInfo,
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
    // `<synthetic>` on the messages Claude Code writes itself.
    model: Option<String>,
    content: Vec<Block>,
}

#[derive(Deserialize)]
struct UserMessage {
    content: Value,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Answer {
    request_id: String,
    /// Why not, when Claude Code refused.
    error: Option<String>,
    #[serde(default)]
    response: Value,
}

/// Claude Code's answer to `get_context_usage`, of which this is the part spoold uses.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContextAnswer {
    total_tokens: i64,
    /// The window Claude Code keeps the conversation within, which can be smaller than
    /// the model's.
    max_tokens: i64,
}

/// Claude Code's answer to `initialize`, of which this is the part spoold uses.
#[derive(Deserialize)]
struct Offer {
    #[serde(default)]
    commands: Vec<SlashCommand>,
    #[serde(default)]
    models: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SlashCommand {
    name: String,
    #[serde(default)]
    description: String,
    /// A shorter description, which the long ones come with.
    menu_description: Option<String>,
    #[serde(default)]
    argument_hint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    value: String,
    display_name: Option<String>,
    description: Option<String>,
    resolved_model: Option<String>,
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

    use spool_api::chat::SubagentStatus;
    use spool_api::usage::UsageView;
    use spool_core::items::NewItem;
    use spool_core::requests::{NewRequest, Place, RequestService};
    use spool_core::settings::Settings;
    use spool_core::tasks::NewTask;
    use spool_core::usage::UsageService;

    use super::*;

    const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-claude.sh");

    struct Rig {
        managers: Managers,
        tasks: TaskService,
        items: ItemService,
        settings: SettingsService,
        limits: UsageService,
        requests: RequestService,
    }

    impl Rig {
        /// Raises a request and has the user handle it at once.
        async fn handle(&self, body: &str, raised_by: Raiser, reply: Option<&str>) {
            let new = NewRequest {
                body: body.into(),
                raised_by,
                task: None,
                item: None,
                place: Place::End,
            };
            let request = self.requests.raise(new).await.unwrap();
            let request = self.requests.close(request.id).await.unwrap();
            self.managers.handled(&request, reply).await.unwrap();
        }

        async fn task(&self, title: &str, dir: Option<&Path>) -> Task {
            let new = NewTask {
                title: title.into(),
                dir: dir.map(|dir| dir.to_string_lossy().into_owned()),
                ..NewTask::default()
            };
            let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
            self.tasks.create(new, today).await.unwrap()
        }
    }

    fn new_folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("spool-test-task-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    async fn managers_running(program: &str) -> Rig {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        let config = Config {
            program: program.into(),
            dir: dir.join("manager"),
            spool_addr: "127.0.0.1:1".into(),
        };
        let tasks = TaskService::new(pool.clone());
        let settings = SettingsService::new(pool.clone());
        let folders = Folders::new(config, tasks.clone(), settings.clone());
        let limits = UsageService::new(pool.clone());
        let usage = PlanUsage::new(limits.clone(), Events::new());
        let requests = RequestService::new(pool.clone());
        let items = ItemService::new(pool.clone());
        let chat = ChatService::new(pool);
        let managers = Managers::new(folders, chat, items.clone(), Events::new(), usage);
        Rig {
            managers,
            tasks,
            items,
            settings,
            limits,
            requests,
        }
    }

    async fn manager_running(program: &str) -> Manager {
        let rig = managers_running(program).await;
        rig.managers.get(Scope::Root).await.unwrap()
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
        let tool = view.messages[1].tool.as_ref().unwrap();
        assert_eq!(tool.name, "Bash");
        assert_eq!(tool.input["command"], "spool queue");
        assert_eq!(tool.output.as_deref(), Some("The queue is empty."));
        assert!(!tool.failed);
    }

    #[tokio::test]
    async fn the_model_is_the_one_the_manager_last_answered_with() {
        let manager = manager_running(FAKE_CLAUDE).await;
        assert_eq!(manager.view().await.unwrap().model, None);

        manager.say("what is next?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));

        manager.say("switch".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 5).await;
        assert_eq!(view.model.as_deref(), Some("claude-test-2"));
    }

    /// A plan usage kept in a database of its own, for the tests that are not about it.
    async fn usage_elsewhere() -> PlanUsage {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        PlanUsage::new(UsageService::new(pool), Events::new())
    }

    /// The same manager after a restart of spoold, which keeps nothing but the database.
    async fn restarted(manager: &Manager) -> Manager {
        let managers = spoold_restarted(manager).await;
        managers.get(manager.scope).await.unwrap()
    }

    /// The managers of a spoold started again on the database of `manager`: none is
    /// started yet.
    async fn spoold_restarted(manager: &Manager) -> Managers {
        let (folders, chat) = (manager.folders.clone(), manager.chat.clone());
        let database = folders.config().dir.with_file_name("spool.db");
        let items = ItemService::new(spool_core::db::open(&database).await.unwrap());
        let usage = usage_elsewhere().await;
        Managers::new(folders, chat, items, Events::new(), usage)
    }

    #[tokio::test]
    async fn the_model_is_known_before_the_first_message_and_from_then_on() {
        let manager = manager_running(FAKE_CLAUDE).await;

        // Starting Claude Code is enough to learn it.
        manager.commands().await.unwrap();
        let view = eventually(&manager, |view| view.model.is_some()).await;
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));
        assert!(view.messages.is_empty() && !view.busy);

        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        manager.new_conversation().await;
        let view = eventually(&manager, |view| view.messages.is_empty()).await;
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));

        let view = restarted(&manager).await.view().await.unwrap();
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));
    }

    #[tokio::test]
    async fn the_chosen_model_survives_a_restart() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.set_model("quick".into()).await.unwrap();

        let manager = restarted(&manager).await;
        let view = manager.view().await.unwrap();
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));

        // The new Claude Code process is asked for it, or it would answer on its default.
        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));
    }

    #[tokio::test]
    async fn a_kept_model_gives_way_to_what_claude_code_says() {
        let manager = manager_running(FAKE_CLAUDE).await;
        let outdated = ManagerModel {
            chosen: None,
            reported: Some("claude-test-0".into()),
        };
        manager
            .chat
            .save_model(Scope::Root, &outdated)
            .await
            .unwrap();

        let manager = restarted(&manager).await;
        let view = manager.view().await.unwrap();
        assert_eq!(view.model.as_deref(), Some("claude-test-0"));

        manager.commands().await.unwrap();
        let current = |view: &ChatView| view.model.as_deref() == Some("claude-test-1");
        eventually(&manager, current).await;
    }

    #[tokio::test]
    async fn the_context_is_counted_once_the_manager_has_replied() {
        let manager = manager_running(FAKE_CLAUDE).await;
        let counted = |tokens| {
            let window = 400_000;
            move |view: &ChatView| view.context == Some(ContextView { tokens, window })
        };

        // Starting Claude Code is not enough: what it would say then is an estimate.
        manager.commands().await.unwrap();
        eventually(&manager, |view| view.model.is_some()).await;
        assert_eq!(manager.view().await.unwrap().context, None);

        manager.say("hello".into()).await.unwrap();
        eventually(&manager, counted(1500)).await;
        manager.say("switch".into()).await.unwrap();
        eventually(&manager, counted(3000)).await;

        // Shown after a restart without starting Claude Code.
        let manager = restarted(&manager).await;
        assert!(counted(3000)(&manager.view().await.unwrap()));

        manager.new_conversation().await;
        let view = eventually(&manager, |view| view.messages.is_empty()).await;
        assert_eq!(view.context, None);
        assert_eq!(
            restarted(&manager).await.view().await.unwrap().context,
            None
        );
    }

    /// Each limit's label, the percentage used and whether it is reached.
    fn limits(view: &UsageView) -> Vec<(&str, Option<f64>, bool)> {
        let limits = view.limits.iter();
        limits
            .map(|limit| (limit.label.as_str(), limit.used, limit.reached))
            .collect()
    }

    /// The plan's usage once the session's limit is used to `used` percent.
    async fn usage_eventually(usage: &PlanUsage, used: f64) -> UsageView {
        for _ in 0..200 {
            let view = usage.view().await.unwrap();
            if view.limits.first().and_then(|limit| limit.used) == Some(used) {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the plan's usage never reached the expected state");
    }

    #[tokio::test]
    async fn the_plans_usage_is_read_when_claude_code_starts_and_as_it_works() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let usage = &rig.managers.usage;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        assert_eq!(usage.view().await.unwrap(), UsageView::default());

        // Starting Claude Code is enough.
        root.commands().await.unwrap();
        let view = usage_eventually(usage, 12.5).await;
        assert_eq!(
            limits(&view),
            [
                ("Session", Some(12.5), false),
                ("Week", Some(40.0), false),
                ("Week (Test)", Some(2.5), false),
            ]
        );

        // A turn says how the limits moved.
        root.say("hello".into()).await.unwrap();
        let view = usage_eventually(usage, 14.0).await;
        assert_eq!(
            limits(&view),
            [
                ("Session", Some(14.0), false),
                ("Week", Some(41.0), false),
                ("Week (Test)", Some(2.5), false),
            ]
        );

        // Shown after a restart of spoold, which keeps nothing but the database.
        let restarted = PlanUsage::new(rig.limits.clone(), Events::new());
        assert_eq!(restarted.view().await.unwrap(), view);
    }

    #[tokio::test]
    async fn a_reached_limit_is_reported() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();

        root.say("use it all".into()).await.unwrap();
        let view = usage_eventually(&rig.managers.usage, 100.0).await;

        assert_eq!(
            limits(&view)[..2],
            [("Session", Some(100.0), true), ("Week", Some(41.0), false),]
        );
        let chat = eventually(&root, |view| !view.busy).await;
        assert_eq!(chat.error.as_deref(), Some("You have hit your limit."));
    }

    #[tokio::test]
    async fn the_plans_usage_is_asked_for_on_demand_but_not_time_and_again() {
        let rig = managers_running(FAKE_CLAUDE).await;

        // Claude Code is started for it, and the answer is waited for.
        rig.managers.refresh_usage().await;
        let view = rig.managers.usage.view().await.unwrap();
        assert_eq!(view.limits.len(), 3);
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let chat = root.view().await.unwrap();
        assert!(chat.messages.is_empty() && !chat.busy);

        // Asked a moment ago: what is kept is served as it is.
        rig.limits.replace(&[]).await.unwrap();
        rig.managers.refresh_usage().await;
        assert_eq!(
            rig.managers.usage.view().await.unwrap(),
            UsageView::default()
        );
    }

    #[tokio::test]
    async fn the_plans_usage_stays_as_it_was_without_claude_code() {
        let rig = managers_running("/nonexistent/claude").await;

        rig.managers.refresh_usage().await;

        assert_eq!(
            rig.managers.usage.view().await.unwrap(),
            UsageView::default()
        );
        let root = rig.managers.get(Scope::Root).await.unwrap();
        assert_eq!(root.view().await.unwrap().error, None);
    }

    #[tokio::test]
    async fn the_commands_are_known_before_the_first_message() {
        let manager = manager_running(FAKE_CLAUDE).await;

        let offered = manager.commands().await.unwrap();

        let names = |view: &CommandsView| -> Vec<String> {
            view.commands
                .iter()
                .map(|command| command.name.clone())
                .collect()
        };
        assert_eq!(
            names(&offered),
            ["deploy", "review", "model", "fast", "vim", "clear"]
        );
        let [deploy, review, _, fast, _, clear] = &offered.commands[..] else {
            panic!("six commands");
        };
        assert_eq!(deploy.argument_hint, "[target]");
        assert!(deploy.choices.is_empty());
        assert_eq!(review.description, "Review the diff");
        assert_eq!(fast.choices, ["on", "off"]);
        // spoold's own, not the one of Claude Code.
        assert_eq!(clear.argument_hint, "");
        let models: Vec<_> = offered
            .models
            .iter()
            .map(|model| (model.value.as_str(), model.name.as_str()))
            .collect();
        assert_eq!(
            models,
            [("default", "Default (recommended)"), ("quick", "Quick")]
        );
        let view = manager.view().await.unwrap();
        assert!(view.messages.is_empty() && !view.busy);

        // The first turn tells which commands only work in a terminal.
        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        let offered = manager.commands().await.unwrap();
        assert_eq!(
            names(&offered),
            ["deploy", "review", "model", "fast", "clear"]
        );
    }

    #[tokio::test]
    async fn the_chosen_model_is_kept_until_another_is_chosen() {
        let manager = manager_running(FAKE_CLAUDE).await;

        manager.set_model("quick".into()).await.unwrap();
        let view = manager.view().await.unwrap();
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));
        assert!(view.messages.is_empty());

        let refused = manager.set_model("nonsense".into()).await;
        assert_eq!(
            refused,
            Err(Refusal::Claude("Model 'nonsense' not found".into()))
        );

        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));

        // A new Claude Code process is asked for the model again.
        manager.say("please crash".into()).await.unwrap();
        eventually(&manager, |view| view.error.is_some()).await;
        manager.new_conversation().await;
        eventually(&manager, |view| view.messages.is_empty()).await;
        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));
    }

    #[tokio::test]
    async fn the_model_cannot_change_during_a_reply_or_without_claude() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.say("delete the old task".into()).await.unwrap();
        eventually(&manager, |view| view.approval.is_some()).await;
        assert_eq!(manager.set_model("quick".into()).await, Err(Refusal::Busy));

        let manager = manager_running("spool-test-no-such-program").await;
        let Err(Refusal::Claude(why)) = manager.commands().await else {
            panic!("there is no Claude Code to ask");
        };
        assert!(why.contains("not installed"), "{why}");
        assert_eq!(manager.view().await.unwrap().error, None);
    }

    #[test]
    fn choices_are_read_from_hints_that_only_list_them() {
        assert_eq!(choices("[on|off]"), ["on", "off"]);
        assert_eq!(choices("consent | revoke"), ["consent", "revoke"]);
        assert_eq!(choices("<low|high|x-high>"), ["low", "high", "x-high"]);
        for hint in [
            "",
            "<model>",
            "[name]",
            "[auto|<tokens>]",
            "<low|max|ultracode [on|off]>",
            "[reconnect|disable [<server>|all]]",
        ] {
            assert!(choices(hint).is_empty(), "{hint}");
        }
    }

    // A view can say the manager is no longer busy while still holding the messages from
    // just before the turn's last one, so the end of a turn is awaited by its last message.
    fn last_says(view: &ChatView, body: &str) -> bool {
        view.messages
            .last()
            .is_some_and(|message| message.body == body)
    }

    #[tokio::test]
    async fn an_approval_waits_for_the_user_and_passes_the_answer_on() {
        let manager = manager_running(FAKE_CLAUDE).await;
        assert_eq!(manager.answer(true).await, Err(Refusal::NothingToAnswer));

        manager.say("delete the old task".into()).await.unwrap();
        let asking = eventually(&manager, |view| view.approval.is_some()).await;

        let approval = asking.approval.unwrap();
        assert_eq!(approval.tool.name, "Bash");
        assert_eq!(approval.tool.input["command"], "spool task delete 3");
        assert_eq!(approval.summary, "spool task delete 3");
        assert!(asking.busy);
        assert_eq!(manager.say("hello?".into()).await, Err(Refusal::Busy));

        manager.answer(false).await.unwrap();
        let view = eventually(&manager, |view| {
            !view.busy && last_says(view, "Left alone.")
        })
        .await;

        assert!(view.approval.is_none());

        manager.say("delete it after all".into()).await.unwrap();
        eventually(&manager, |view| view.approval.is_some()).await;
        manager.answer(true).await.unwrap();
        eventually(&manager, |view| !view.busy && last_says(view, "Deleted.")).await;
    }

    #[tokio::test]
    async fn a_reply_can_be_stopped() {
        let manager = manager_running(FAKE_CLAUDE).await;
        assert_eq!(manager.stop().await, Err(Refusal::NotWorking));

        manager.say("delete the old task".into()).await.unwrap();
        eventually(&manager, |view| view.approval.is_some()).await;
        manager.stop().await.unwrap();
        let view = eventually(&manager, |view| !view.busy).await;

        assert!(view.approval.is_none());
        assert_eq!(view.error, None);

        // The manager still answers afterwards.
        manager.say("hello again".into()).await.unwrap();
        eventually(&manager, |view| {
            !view.busy
                && view
                    .messages
                    .last()
                    .is_some_and(|last| last.body == "On it.")
        })
        .await;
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

    fn subagents(view: &ChatView) -> Vec<(&str, SubagentStatus)> {
        view.subagents
            .iter()
            .map(|subagent| (subagent.description.as_str(), subagent.status))
            .collect()
    }

    #[tokio::test]
    async fn subagents_are_listed_apart_from_the_conversation() {
        let manager = manager_running(FAKE_CLAUDE).await;

        manager.say("start two subagents".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 4).await;

        // What the subagents did is not the manager's doing.
        assert_eq!(
            transcript(&view)[1..],
            [
                (
                    ApiRole::Tool,
                    r#"Agent {"description":"Run echo hi","prompt":"Do it.","run_in_background":false,"subagent_type":"general-purpose"}"#
                ),
                (
                    ApiRole::Tool,
                    r#"Agent {"description":"Run false","prompt":"Do it.","run_in_background":false,"subagent_type":"general-purpose"}"#
                ),
                (ApiRole::Manager, "Both are back."),
            ]
        );
        let call = view.messages[2].tool.as_ref().unwrap();
        assert_eq!(call.output.as_deref(), Some("The subagent failed."));
        assert!(call.failed);
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));

        assert_eq!(
            subagents(&view),
            [
                ("Run echo hi", SubagentStatus::Finished),
                ("Run false", SubagentStatus::Failed),
            ]
        );
        let [first, second] = &view.subagents[..] else {
            panic!("two subagents");
        };
        assert_eq!((first.tokens, first.tool_uses), (Some(21289), 1));
        assert!(
            first
                .ended_at
                .is_some_and(|ended| ended >= first.started_at)
        );
        assert_eq!(first.last_message.as_deref(), Some("It printed hi."));
        assert_eq!(first.steps.len(), 1);
        assert_eq!(first.steps[0].summary, "echo hi");
        assert_eq!(first.steps[0].tool.output.as_deref(), Some("hi"));
        assert!(second.steps[0].tool.failed);

        // The next message clears those that ended.
        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 7).await;
        assert!(view.subagents.is_empty());
    }

    async fn unread(managers: &Managers, scope: Scope) -> Option<ApiUnread> {
        let task_id = scope.task_id().map(|id| id.0);
        let statuses = managers.statuses().await.unwrap();
        let status = statuses.iter().find(|status| status.task_id == task_id);
        status.and_then(|status| status.unread)
    }

    #[tokio::test]
    async fn a_finished_turn_leaves_the_chat_unread_until_it_is_seen() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        assert_eq!(unread(&rig.managers, Scope::Root).await, None);

        root.say("hello".into()).await.unwrap();
        eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(
            unread(&rig.managers, Scope::Root).await,
            Some(ApiUnread::Finished)
        );

        rig.managers.seen(Scope::Root).await.unwrap();
        assert_eq!(unread(&rig.managers, Scope::Root).await, None);
    }

    #[tokio::test]
    async fn a_turn_that_failed_is_marked_as_failed() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let failed = Some(ApiUnread::Failed);

        root.say("please crash".into()).await.unwrap();
        eventually(&root, |view| view.error.is_some()).await;
        assert_eq!(unread(&rig.managers, Scope::Root).await, failed);

        rig.managers.seen(Scope::Root).await.unwrap();
        root.say("use it all".into()).await.unwrap();
        let refused = |view: &ChatView| view.error.as_deref() == Some("You have hit your limit.");
        eventually(&root, refused).await;
        assert_eq!(unread(&rig.managers, Scope::Root).await, failed);

        let rig = managers_running("spool-test-no-such-program").await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        root.say("hello".into()).await.unwrap();
        eventually(&root, |view| view.error.is_some()).await;
        assert_eq!(unread(&rig.managers, Scope::Root).await, failed);
    }

    #[tokio::test]
    async fn a_turn_the_user_stopped_leaves_nothing_unread() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();

        root.say("delete the old task".into()).await.unwrap();
        eventually(&root, |view| view.approval.is_some()).await;
        root.stop().await.unwrap();
        eventually(&root, |view| !view.busy).await;

        assert_eq!(unread(&rig.managers, Scope::Root).await, None);
    }

    #[tokio::test]
    async fn turns_the_user_did_not_start_are_marked_too() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let scope = Scope::Task(task.id);
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let export = rig.managers.get(scope).await.unwrap();
        let finished = Some(ApiUnread::Finished);

        let asked = export.hear("where are you?".into(), Scope::Root).await;
        asked.unwrap();
        eventually(&export, |view| !view.busy && view.messages.len() == 2).await;
        // The root manager's turn is to hear the answer.
        eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(unread(&rig.managers, scope).await, finished);
        assert_eq!(unread(&rig.managers, Scope::Root).await, finished);

        rig.managers.seen(scope).await.unwrap();
        rig.managers.seen(Scope::Root).await.unwrap();
        rig.handle("v1 or v2 schema?", Raiser::Manager(scope), Some("v2"))
            .await;
        eventually(&export, |view| !view.busy && view.messages.len() == 5).await;
        assert_eq!(unread(&rig.managers, scope).await, finished);
        assert_eq!(unread(&rig.managers, Scope::Root).await, None);
    }

    #[tokio::test]
    async fn an_unread_chat_is_listed_after_a_restart_though_its_manager_is_not_started() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let scope = Scope::Task(task.id);
        let export = rig.managers.get(scope).await.unwrap();
        export.say("hello".into()).await.unwrap();
        eventually(&export, |view| !view.busy && view.messages.len() == 3).await;

        let managers = spoold_restarted(&export).await;
        let statuses = managers.statuses().await.unwrap();

        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].task_id, Some(task.id.0));
        assert_eq!(statuses[0].unread, Some(ApiUnread::Finished));
        assert!(!statuses[0].busy && !statuses[0].asking);

        // Seeing it is announced once, and starts no manager.
        let mut announced = managers.events.counter();
        managers.seen(scope).await.unwrap();
        managers.seen(scope).await.unwrap();
        assert_eq!(announced(), 1);
        assert!(managers.statuses().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn clearing_a_chat_leaves_nothing_unread() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        root.say("hello".into()).await.unwrap();
        eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        assert!(unread(&rig.managers, Scope::Root).await.is_some());

        root.new_conversation().await;

        // The new conversation is recorded a moment after the old one is let go of.
        for _ in 0..200 {
            if unread(&rig.managers, Scope::Root).await.is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the cleared chat stayed unread");
    }

    async fn busy(rig: &Rig) -> bool {
        rig.managers.statuses().await.unwrap()[0].busy
    }

    #[tokio::test]
    async fn a_background_subagent_outlives_the_turn_that_started_it() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let manager = rig.managers.get(Scope::Root).await.unwrap();

        let asked = manager.say("watch the build in the background".into());
        asked.await.unwrap();
        let view = eventually(&manager, |view| {
            !view.busy
                && view
                    .subagents
                    .iter()
                    .any(|subagent| subagent.tokens.is_some())
        })
        .await;

        assert_eq!(
            subagents(&view),
            [("Watch the build", SubagentStatus::Running)]
        );
        assert_eq!(view.subagents[0].tokens, Some(17888));
        assert_eq!(view.subagents[0].ended_at, None);
        assert_eq!(
            view.messages[1].tool.as_ref().unwrap().output.as_deref(),
            Some("Async agent launched successfully.")
        );
        // The markers count it as work going on, though the manager can be spoken to.
        assert!(busy(&rig).await);

        manager.say("is it done?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 5).await;
        assert_eq!(
            subagents(&view),
            [("Watch the build", SubagentStatus::Finished)]
        );
        assert_eq!(
            view.subagents[0].steps[0].tool.output.as_deref(),
            Some("built")
        );
        assert!(!busy(&rig).await);
    }

    #[tokio::test]
    async fn stopping_the_manager_stops_its_subagents() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.say("start a long subagent".into()).await.unwrap();
        let view = eventually(&manager, |view| {
            view.subagents
                .iter()
                .any(|subagent| !subagent.steps.is_empty())
        })
        .await;
        assert!(view.busy);
        assert_eq!(
            subagents(&view),
            [
                ("Run for a long time", SubagentStatus::Running),
                ("Run in the background", SubagentStatus::Running),
            ]
        );

        manager.stop().await.unwrap();
        let view = eventually(&manager, |view| !view.busy).await;

        assert_eq!(
            subagents(&view),
            [
                ("Run for a long time", SubagentStatus::Stopped),
                ("Run in the background", SubagentStatus::Stopped),
            ]
        );
        assert_eq!(view.subagents[0].tokens, Some(20005));
        assert_eq!(view.subagents[1].tokens, None);
    }

    #[tokio::test]
    async fn subagents_end_with_their_claude_code() {
        let running = |view: &ChatView| {
            !view.busy && subagents(view) == [("Watch the build", SubagentStatus::Running)]
        };
        let manager = manager_running(FAKE_CLAUDE).await;
        let ask = || manager.say("watch the build in the background".into());

        ask().await.unwrap();
        eventually(&manager, running).await;
        manager.say("please crash".into()).await.unwrap();
        let view = eventually(&manager, |view| view.error.is_some()).await;
        assert_eq!(
            subagents(&view),
            [("Watch the build", SubagentStatus::Stopped)]
        );

        manager.new_conversation().await;
        let view = eventually(&manager, |view| view.messages.is_empty()).await;
        assert!(view.subagents.is_empty());

        // A restarted spoold knows of none, whatever was running before.
        ask().await.unwrap();
        eventually(&manager, running).await;
        let view = restarted(&manager).await.view().await.unwrap();
        assert_eq!(view.messages.len(), 3);
        assert!(view.subagents.is_empty());
    }

    #[tokio::test]
    async fn what_subagents_do_is_announced_in_one_go() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let manager = rig.managers.get(Scope::Root).await.unwrap();
        // Claude Code is started first, so that only the turn is counted.
        manager.commands().await.unwrap();
        eventually(&manager, |view| view.model.is_some()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut announced = rig.managers.events.counter();

        manager.say("start a long subagent".into()).await.unwrap();
        eventually(&manager, |view| {
            view.subagents
                .iter()
                .any(|subagent| subagent.tokens.is_some())
        })
        .await;
        tokio::time::sleep(PROGRESS_INTERVAL * 2).await;

        // Six at once: the message, the two Agent calls, the two subagents starting and
        // the background one's launch. Then one for the step and its count together.
        assert_eq!(announced(), 7);
    }

    fn items(view: &ChatView) -> Vec<Option<i64>> {
        view.subagents
            .iter()
            .map(|subagent| subagent.item_id)
            .collect()
    }

    #[tokio::test]
    async fn a_subagent_is_linked_to_the_item_of_the_task_it_names() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let export = rig.task("export", Some(&new_folder())).await;
        let billing = rig.task("billing", Some(&new_folder())).await;
        // Items 1 and 2 are the export's, item 3 is the billing's and there is no item 99.
        for (title, task) in [
            ("endpoint", &export),
            ("importer", &export),
            ("tax", &billing),
        ] {
            let new = NewItem {
                title: title.into(),
                task: task.id.0.to_string(),
            };
            rig.items.create(new).await.unwrap();
        }
        let manager = rig.managers.get(Scope::Task(export.id)).await.unwrap();

        manager.say("work on the items".into()).await.unwrap();
        let view = eventually(&manager, |view| {
            !view.busy && view.subagents.len() == 3 && view.subagents[2].tool_uses == 1
        })
        .await;

        // By the description, by `spool start 2`, and not at all.
        assert_eq!(items(&view), [Some(1), Some(2), None]);
        let statuses = rig.managers.statuses().await.unwrap();
        assert_eq!(statuses[0].items, [1, 2]);

        // An ended subagent keeps its item, which is no longer being worked on.
        manager.say("wrap up the items".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 7).await;
        assert_eq!(items(&view), [Some(1), Some(2), None]);
        assert_eq!(view.subagents[2].status, SubagentStatus::Running);
        assert!(rig.managers.statuses().await.unwrap()[0].items.is_empty());
    }

    #[tokio::test]
    async fn the_root_managers_subagents_are_not_linked() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let export = rig.task("export", Some(&new_folder())).await;
        let new = NewItem {
            title: "endpoint".into(),
            task: export.id.0.to_string(),
        };
        rig.items.create(new).await.unwrap();
        let manager = rig.managers.get(Scope::Root).await.unwrap();

        manager.say("work on the items".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.subagents.len() == 3).await;

        assert_eq!(items(&view), [None, None, None]);
    }

    #[tokio::test]
    async fn a_task_manager_runs_in_the_task_folder_with_its_own_conversation() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let folder = new_folder();
        let task = rig.task("export", Some(&folder)).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let export = rig.managers.get(Scope::Task(task.id)).await.unwrap();

        export.say("where are you?".into()).await.unwrap();
        let view = eventually(&export, |view| !view.busy && view.messages.len() == 2).await;

        let reply = &view.messages[1].body;
        assert!(
            reply.ends_with(folder.file_name().unwrap().to_str().unwrap()),
            "{reply}"
        );
        assert_eq!(view.dir, folder.to_string_lossy());
        assert!(root.view().await.unwrap().messages.is_empty());
    }

    #[tokio::test]
    async fn a_task_without_a_folder_runs_in_the_default_one() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let folder = new_folder();
        let task = rig.task("export", None).await;
        let manager = rig.managers.get(Scope::Task(task.id)).await.unwrap();
        let kept_by_spoold = manager.view().await.unwrap().dir;
        assert!(kept_by_spoold.ends_with(&format!("manager/tasks/{}", task.id.0)));

        let settings = Settings {
            default_task_dir: Some(folder.to_string_lossy().into_owned()),
        };
        rig.settings.save(settings).await.unwrap();
        manager.say("where are you?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 2).await;

        assert_eq!(view.dir, folder.to_string_lossy());
        assert!(view.messages[1].body.ends_with(&view.dir), "{view:?}");
    }

    #[tokio::test]
    async fn a_manager_whose_folder_changed_starts_over() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let scope = Scope::Task(task.id);
        let manager = rig.managers.get(scope).await.unwrap();
        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && !view.messages.is_empty()).await;

        let moved_to = new_folder();
        let dir = moved_to.to_string_lossy();
        rig.tasks
            .set_dir(&task.id.0.to_string(), Some(&dir))
            .await
            .unwrap();
        rig.managers.moved(scope).await.unwrap();
        let view = eventually(&manager, |view| view.messages.is_empty()).await;
        assert_eq!(view.dir, dir);

        manager.say("where are you?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 2).await;
        assert!(view.messages[1].body.ends_with(&*dir), "{view:?}");
    }

    #[tokio::test]
    async fn a_missing_task_folder_is_reported() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let missing = Path::new("/spool-test/no/such/folder");
        let task = rig.task("export", Some(missing)).await;
        let manager = rig.managers.get(Scope::Task(task.id)).await.unwrap();

        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| view.error.is_some()).await;

        assert!(view.error.unwrap().contains("does not exist"));
    }

    #[tokio::test]
    async fn a_task_manager_answers_the_root_manager_but_not_about_the_users_turns() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let export = rig.managers.get(Scope::Task(task.id)).await.unwrap();

        let asked = export.hear("where are you?".into(), Scope::Root).await;
        asked.unwrap();
        let told = eventually(&export, |view| !view.busy && view.messages.len() == 2).await;
        let heard = eventually(&root, |view| !view.busy && view.messages.len() == 3).await;

        assert_eq!(told.messages[0].role, ApiRole::Peer);
        assert_eq!(told.messages[0].body, "where are you?");
        assert_eq!(told.messages[0].from_task, None);
        assert_eq!(heard.messages[0].role, ApiRole::Peer);
        assert_eq!(heard.messages[0].body, "ok");
        assert_eq!(heard.messages[0].from_task, Some(task.id.0));
        assert_eq!(heard.messages[2].body, "On it.");

        export.say("where are you?".into()).await.unwrap();
        eventually(&export, |view| !view.busy && view.messages.len() == 4).await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert_eq!(root.view().await.unwrap().messages.len(), 3);
    }

    #[tokio::test]
    async fn what_another_manager_says_waits_until_the_manager_is_free() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let export = rig.managers.get(Scope::Task(task.id)).await.unwrap();
        export.say("delete the old task".into()).await.unwrap();
        eventually(&export, |view| view.approval.is_some()).await;

        export.hear("hello".into(), Scope::Root).await.unwrap();
        export.answer(false).await.unwrap();
        let view = eventually(&export, |view| !view.busy && view.messages.len() == 6).await;
        let heard = eventually(&root, |view| !view.messages.is_empty()).await;

        assert_eq!(
            transcript(&view)[2..],
            [
                (ApiRole::Manager, "Left alone."),
                (ApiRole::Peer, "hello"),
                (ApiRole::Tool, "spool queue"),
                (ApiRole::Manager, "On it."),
            ]
        );
        assert_eq!(heard.messages[0].body, "On it.");
    }

    #[tokio::test]
    async fn the_root_manager_hears_of_a_turn_that_was_cleared_or_stopped() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let export = rig.managers.get(Scope::Task(task.id)).await.unwrap();
        let ask = || export.hear("delete the old task".into(), Scope::Root);

        ask().await.unwrap();
        eventually(&export, |view| view.approval.is_some()).await;
        export.new_conversation().await;
        let heard = eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        assert!(heard.messages[0].body.contains("cleared"), "{heard:?}");

        ask().await.unwrap();
        eventually(&export, |view| view.approval.is_some()).await;
        export.stop().await.unwrap();
        let heard = eventually(&root, |view| !view.busy && view.messages.len() == 6).await;
        assert!(heard.messages[3].body.contains("stopped"), "{heard:?}");
    }

    #[test]
    fn the_handled_message_carries_the_reply_when_there_is_one() {
        assert_eq!(
            handled_message("merge PR #12", Some("  ")),
            r#"Queue item "merge PR #12" handled by the user"#
        );
        assert_eq!(
            handled_message("keep the old endpoint?", Some(" remove it ")),
            r#"Queue item "keep the old endpoint?" handled by the user with note: remove it"#
        );
    }

    #[tokio::test]
    async fn a_handled_request_is_told_to_the_manager_who_raised_it_and_to_nobody_else() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let task = rig.task("export", Some(&new_folder())).await;
        let by_export = Raiser::Manager(Scope::Task(task.id));

        rig.handle("call the bank", Raiser::User, Some("called"))
            .await;
        assert!(rig.managers.statuses().await.unwrap().is_empty());

        rig.handle("v1 or v2 schema?", by_export, Some("v2")).await;
        let export = rig.managers.get(Scope::Task(task.id)).await.unwrap();
        let view = eventually(&export, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(
            transcript(&view),
            [
                (
                    ApiRole::Queue,
                    r#"Queue item "v1 or v2 schema?" handled by the user with note: v2"#
                ),
                (ApiRole::Tool, "spool queue"),
                (ApiRole::Manager, "On it."),
            ]
        );

        // The turn was not asked for by the root manager, which hears nothing of it.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        assert!(root.view().await.unwrap().messages.is_empty());

        rig.handle("merge PR #12", Raiser::Manager(Scope::Root), None)
            .await;
        let view = eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.messages[0].role, ApiRole::Queue);
        assert_eq!(
            view.messages[0].body,
            r#"Queue item "merge PR #12" handled by the user"#
        );
    }

    #[tokio::test]
    async fn a_handled_request_waits_until_the_manager_is_free() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        root.say("delete the old task".into()).await.unwrap();
        eventually(&root, |view| view.approval.is_some()).await;

        rig.handle("merge PR #12", Raiser::Manager(Scope::Root), None)
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(root.view().await.unwrap().messages.len(), 2);

        root.answer(false).await.unwrap();
        let view = eventually(&root, |view| !view.busy && view.messages.len() == 6).await;
        assert_eq!(
            transcript(&view)[2..],
            [
                (ApiRole::Manager, "Left alone."),
                (
                    ApiRole::Queue,
                    r#"Queue item "merge PR #12" handled by the user"#
                ),
                (ApiRole::Tool, "spool queue"),
                (ApiRole::Manager, "On it."),
            ]
        );
    }

    #[tokio::test]
    async fn a_handled_request_reaches_the_conversation_that_followed_a_cleared_one() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let by_root = Raiser::Manager(Scope::Root);
        let starts_with_the_queue = |view: &ChatView| {
            !view.busy && view.messages.len() == 3 && view.messages[0].role == ApiRole::Queue
        };

        root.say("hello".into()).await.unwrap();
        eventually(&root, |view| !view.busy && view.messages.len() == 3).await;
        root.new_conversation().await;
        eventually(&root, |view| view.messages.is_empty()).await;
        rig.handle("merge PR #12", by_root, None).await;
        eventually(&root, starts_with_the_queue).await;

        // Handled while the manager was busy, in a conversation that was then cleared.
        root.say("delete the old task".into()).await.unwrap();
        eventually(&root, |view| view.approval.is_some()).await;
        rig.handle("v1 or v2 schema?", by_root, Some("v2")).await;
        root.new_conversation().await;
        let view = eventually(&root, starts_with_the_queue).await;
        assert!(view.messages[0].body.ends_with("with note: v2"), "{view:?}");
    }

    #[tokio::test]
    async fn empty_messages_are_refused() {
        let manager = manager_running(FAKE_CLAUDE).await;

        assert_eq!(manager.say("  \n".into()).await, Err(Refusal::EmptyMessage));
    }

    fn png() -> NewImage {
        NewImage::new(b"\x89PNG\r\n\x1a\n".to_vec()).unwrap()
    }

    #[tokio::test]
    async fn images_reach_the_manager_and_stay_in_the_conversation() {
        let manager = manager_running(FAKE_CLAUDE).await;
        let gif = NewImage::new(b"GIF89a".to_vec()).unwrap();

        let sent = manager.say_with("look".into(), vec![png(), gif]).await;
        sent.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 2).await;

        assert_eq!(view.messages[0].body, "look");
        assert_eq!(view.messages[0].images.len(), 2);
        assert_eq!(view.messages[1].body, "Seen: text image/png image/gif");
        let id = spool_core::chat::ImageId(view.messages[0].images[0]);
        let kept = manager.chat.image(id).await.unwrap();
        assert_eq!(kept.data, png().data());

        // An image needs no text with it.
        manager.say_with(" ".into(), vec![png()]).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 4).await;

        assert_eq!(view.messages[2].body, "");
        assert_eq!(view.messages[3].body, "Seen: image/png");
    }

    #[tokio::test]
    async fn too_many_images_are_refused() {
        let manager = manager_running(FAKE_CLAUDE).await;
        let images = vec![png(); chat::MAX_IMAGES + 1];

        let refused = manager.say_with("look".into(), images).await;

        assert_eq!(refused, Err(Refusal::TooManyImages));
    }

    #[test]
    fn a_message_is_text_or_blocks_with_the_images_in_base64() {
        let image = json!({
            "type": "image",
            "source": { "type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo=" },
        });

        assert_eq!(content("hello".into(), &[]), json!("hello"));
        assert_eq!(
            content("look".into(), &[png()]),
            json!([{ "type": "text", "text": "look" }, image])
        );
        assert_eq!(content(String::new(), &[png()]), json!([image]));
    }
}
