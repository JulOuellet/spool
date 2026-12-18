//! Managers: agents that spoold keeps running, which are Claude Code processes. There is
//! one root manager and one manager per task, each started when it is first spoken to.
//! A standalone chat is run the same way, though it manages nothing: it has a prompt of
//! its own, a folder the user chose, and no dealings with the managers.
//! What is said to an agent and heard from it is in the terms of `agent`; how that travels
//! is the affair of the adapter there.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Utc;
use spool_api::chat::{
    ApprovalView, ChatView, CommandView, CommandsView, ContextView, ManagerStatus, MessageView,
    ModelView, Role as ApiRole, SubagentEnd as ApiSubagentEnd, SubagentStatus,
    ToolCall as ApiToolCall, Unread as ApiUnread,
};
use spool_core::chat::{
    self, ChatService, ContextUsage, EndedSubagent, ManagerModel, Message, NewImage, Role, Scope,
    SubagentEnd, ToolCall, Unread,
};
use spool_core::items::{ItemId, ItemService};
use spool_core::requests::{Raiser, Request};
use spool_core::settings::SettingsService;
use spool_core::standalone::StandaloneService;
use spool_core::tasks::{Task, TaskService};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::events::Events;
use crate::usage::PlanUsage;

mod agent;
mod subagents;

use agent::{Agent, Approval, Ask, Event, Launch, Offer, Part, SubagentNews, Tool};
use subagents::{Change, Outcome, Subagents, described_item, items_ran};

const PROMPT: &str = include_str!("manager_prompt.md");
const ROOT_PROMPT: &str = include_str!("manager_prompt_root.md");
const TASK_PROMPT: &str = include_str!("manager_prompt_task.md");
// All a standalone chat is told: it gets none of the managers' instructions.
const CHAT_PROMPT: &str = include_str!("chat_prompt.md");
const NOTES: &str = include_str!("manager_notes.md");
const COMMAND_BUFFER: usize = 16;
// A tool can return a whole file or a long log; the chat keeps the beginning.
const OUTPUT_LENGTH: usize = 20_000;
// A skill's description can run to a page; the list of commands shows a line of it.
const DESCRIPTION_LENGTH: usize = 200;
// Claude Code answers a request within a second or two of starting.
const ANSWER_TIME: Duration = Duration::from_secs(20);
// A subagent at work writes several lines a second; clients hear of them this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);
// The chat's own command for a new conversation, offered in place of the agent's.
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
    chats: StandaloneService,
}

impl Folders {
    pub fn new(
        config: Config,
        tasks: TaskService,
        settings: SettingsService,
        chats: StandaloneService,
    ) -> Self {
        Self {
            config: Arc::new(config),
            tasks,
            settings,
            chats,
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
            // A closed chat has no folder to run in: it runs nothing.
            Scope::Standalone(id) => Ok(self.chats.find_open(id).await?.dir.into()),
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
    /// A standalone chat is told the same way, and reopened if it was closed: the user
    /// has just answered it. Nobody is told about a request of the user's own.
    pub async fn handled(&self, request: &Request, reply: Option<&str>) -> spool_core::Result<()> {
        if let Raiser::Manager(scope) = request.raised_by {
            if let Scope::Standalone(id) = scope {
                self.folders.chats.set_closed(id, false).await?;
            }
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
                    chat_id: scope.standalone_id().map(|id| id.0),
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
            chat_id: scope.standalone_id().map(|id| id.0),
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
    SetEffort {
        effort: Option<String>,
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
    /// The reasoning level Claude Code last said it works at, kept like the model; none
    /// too for a model that has no levels.
    effort: Option<String>,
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
        let ManagerModel {
            chosen,
            reported,
            chosen_effort,
            reported_effort,
        } = chat.model(scope).await?;
        let state = Arc::new(Mutex::new(State {
            session,
            model: reported,
            effort: reported_effort,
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
            agent: None,
            reports,
            waiting: VecDeque::new(),
            reporting: false,
            progress_due: None,
            waking: Vec::new(),
            chosen_model: chosen,
            chosen_effort,
            own_turn: None,
            ended: Vec::new(),
            owed: HashSet::new(),
            report_next: false,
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
                    name: approval.tool.name.clone(),
                    input: approval.tool.input.clone(),
                    output: None,
                    failed: false,
                },
                summary: approval.tool.summary(),
            }),
            error: state.error.clone(),
            model: state.model.clone(),
            effort: state.effort.clone(),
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

    /// Changes the reasoning level the manager works at, once Claude Code has taken it.
    /// Without a level, Claude Code goes back to the one it picks for the model.
    pub async fn set_effort(&self, effort: Option<String>) -> Result<(), Refusal> {
        if lock(&self.state).busy {
            return Err(Refusal::Busy);
        }
        let (reply, answer) = oneshot::channel();
        self.send(Command::SetEffort { effort, reply }).await;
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

/// The background task's side: owns the agent, and with it the process.
struct Worker {
    scope: Scope,
    folders: Folders,
    chat: ChatService,
    items: ItemService,
    events: Events,
    usage: PlanUsage,
    state: Arc<Mutex<State>>,
    agent: Option<Agent>,
    reports: mpsc::UnboundedSender<Report>,
    /// What other managers and the queue said while this one was busy, and who said it.
    waiting: VecDeque<(String, Sender)>,
    /// Whether the turn being worked on was asked for by the root manager, which is
    /// then told how it ended.
    reporting: bool,
    /// When clients are next told what the subagents did, if they did anything since
    /// the last time.
    progress_due: Option<Instant>,
    /// Who waits to hear that Claude Code has said what it offers.
    waking: Vec<Reply>,
    /// The model the user chose, asked for again each time Claude Code is started,
    /// since it only holds for the process it was set in. Stored with `State::model`.
    chosen_model: Option<String>,
    /// The reasoning level the user chose, asked for again like the model. Stored with
    /// `State::effort`.
    chosen_effort: Option<String>,
    /// Set while the turn being worked on is one the agent started by itself.
    own_turn: Option<OwnTurn>,
    /// The subagents that ended in the background during the turn being worked on. The
    /// agent reacts to each with a turn of its own once this one is over, so their ends
    /// are recorded then, each before the reply it gets.
    ended: Vec<Outcome>,
    /// The running subagents that were started in a turn the root manager asked for.
    owed: HashSet<String>,
    /// Whether the next turn the agent starts by itself is its reaction to the end of
    /// one of those, which the root manager is told the outcome of.
    report_next: bool,
}

/// A turn the agent started by itself, as it does when a subagent in the background ends.
struct OwnTurn {
    /// Whether the manager has said or done anything in it yet. Some of these turns
    /// stay empty.
    spoke: bool,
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
                    Some(Command::SetEffort { effort, reply }) => {
                        self.set_effort(effort, reply).await
                    }
                    Some(Command::Usage { reply }) => self.ask_usage_for(reply).await,
                    None => break,
                },
                event = next_event(&mut self.agent) => match event {
                    Some(event) => self.heard(event).await,
                    None => self.stopped().await,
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
        self.ask(Ask::Turn { text, images }).await;
    }

    /// How a manager is named to another one.
    async fn name_of(&self, scope: Scope) -> String {
        match scope {
            Scope::Root => "the main manager".into(),
            Scope::Task(id) => match self.folders.tasks.find(&id.0.to_string()).await {
                Ok(task) => format!("the manager of {}", task_name(&task)),
                Err(_) => format!("the manager of task #{}", id.0),
            },
            // Never heard by a manager: a standalone chat tells them nothing.
            Scope::Standalone(_) => "a chat of the user's".into(),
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
        self.changed();
        self.ask(Ask::Answer { approval, allow }).await;
    }

    /// Asks the agent to abandon the turn. The turn then ends as any other does, and the
    /// agent stays ready for the next message.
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
        self.ask(Ask::Interrupt).await;
    }

    /// Starts the agent if it is not running, and asks it what it offers and which model
    /// and reasoning level it works with. None of that reaches a model.
    async fn wake(&mut self, session: &Session) -> Result<(), String> {
        if self.agent.is_some() {
            return Ok(());
        }
        self.agent = Some(self.spawn(session).await?);
        self.ask(Ask::Offer).await;
        if let Some(model) = self.chosen_model.clone() {
            let reply = None;
            self.ask(Ask::SetModel { model, reply }).await;
        }
        if let Some(effort) = self.chosen_effort.clone() {
            let (effort, reply) = (Some(effort), None);
            self.ask(Ask::SetEffort { effort, reply }).await;
        }
        // Asked last: requests are answered in order, so this tells what was chosen.
        self.ask(Ask::Model).await;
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
            Ok(()) => {
                let reply = Some(reply);
                self.ask(Ask::SetModel { model, reply }).await;
            }
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    async fn set_effort(&mut self, effort: Option<String>, reply: Reply) {
        if lock(&self.state).busy {
            return drop(reply.send(Err("The manager is still working.".into())));
        }
        match self.awake().await {
            Ok(()) => {
                let reply = Some(reply);
                self.ask(Ask::SetEffort { effort, reply }).await;
            }
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    /// Handles the agent's answer to a change of the reasoning level: `effort` was asked
    /// for and `applied` is in force. Says whether the agent took the level.
    async fn effort_set(
        &mut self,
        effort: Option<String>,
        applied: Option<String>,
        by_user: bool,
    ) -> Result<(), String> {
        // No level asked for leaves the choice to the agent, whatever it picks.
        let taken = effort.is_none() || effort == applied;
        lock(&self.state).effort = applied;
        let refusal = match (&effort, taken) {
            (Some(level), false) => Err(format!("The model cannot work at the level {level}.")),
            _ => Ok(()),
        };
        if taken {
            self.chosen_effort = effort;
        } else if by_user {
            // The agent may have settled on a level between the two: back to the choice
            // that stood.
            let (effort, reply) = (self.chosen_effort.clone(), None);
            self.ask(Ask::SetEffort { effort, reply }).await;
        }
        self.keep_model().await;
        self.changed();
        refusal
    }

    /// After the user changed the model to `model`: a chosen reasoning level stays if the
    /// new model has it, and gives way to the model's own otherwise. Either way the agent
    /// is asked for the level now in force.
    async fn model_changed(&mut self, model: &str) {
        let lacking = self.chosen_effort.as_ref().is_some_and(|effort| {
            let state = lock(&self.state);
            let models = state.offer.iter().flat_map(|offer| &offer.models);
            let named = |offered: &&agent::Model| {
                offered.value == model || offered.resolved.as_deref() == Some(model)
            };
            models
                .filter(named)
                .any(|model| !model.efforts.contains(effort))
        });
        if lacking {
            self.chosen_effort = None;
            let (effort, reply) = (None, None);
            self.ask(Ask::SetEffort { effort, reply }).await;
        } else {
            self.ask(Ask::Model).await;
        }
    }

    /// Notes the reasoning level the agent says it works at, when that is news.
    async fn works_at(&mut self, effort: Option<String>) {
        {
            let mut state = lock(&self.state);
            if state.effort == effort {
                return;
            }
            state.effort = effort;
        }
        self.keep_model().await;
        self.changed();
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
        let (reported, reported_effort) = {
            let state = lock(&self.state);
            (state.model.clone(), state.effort.clone())
        };
        let model = ManagerModel {
            chosen: self.chosen_model.clone(),
            reported,
            chosen_effort: self.chosen_effort.clone(),
            reported_effort,
        };
        if let Err(err) = self.chat.save_model(self.scope, &model).await {
            error!(%err, "could not save the manager's model");
        }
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
            self.ask(Ask::Limits { reply: None }).await;
        }
    }

    /// As `ask_usage`, for a route that waits for the answer and has checked that it is
    /// time to ask. Starts Claude Code if it is not running.
    async fn ask_usage_for(&mut self, reply: Reply) {
        match self.awake().await {
            Ok(()) => {
                let reply = Some(reply);
                self.ask(Ask::Limits { reply }).await;
            }
            Err(message) => drop(reply.send(Err(message))),
        }
    }

    /// Lets go of the agent, which ends its process and with it its subagents and what
    /// it was asked.
    fn end(&mut self) {
        self.agent = None;
        lock(&self.state).subagents.stop_all(Utc::now());
        self.waking.clear();
        self.own_turn = None;
        self.ended.clear();
        self.owed.clear();
        self.report_next = false;
    }

    async fn new_conversation(&mut self) {
        self.end();
        // What the user answered in the queue is not lost with the conversation: it is
        // told to the new one.
        self.waiting.retain(|(_, from)| *from == Sender::Queue);
        {
            let mut state = lock(&self.state);
            // The model is the manager's, not the conversation's: the next one runs on it,
            // at the same reasoning level.
            let model = state.model.take();
            let effort = state.effort.take();
            *state = State {
                model,
                effort,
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

    /// Handles one thing the agent said.
    async fn heard(&mut self, event: Event) {
        match event {
            Event::Delta(text) => {
                lock(&self.state).draft.push_str(&text);
                self.events.chat_delta(self.scope, text);
            }
            Event::Subagent(news) => {
                // Looked up before the lock is taken, which cannot be held while waiting.
                let item = self.own_item(described_item(&news)).await;
                let started = match &news {
                    SubagentNews::Started { id, call, .. } => Some((id.clone(), call.clone())),
                    _ => None,
                };
                let ended = match &news {
                    SubagentNews::Ended { id, .. } => Some(id.clone()),
                    _ => None,
                };
                let (change, outcome) = {
                    let mut state = lock(&self.state);
                    let change = state.subagents.heard(news, item, Utc::now());
                    let ended = ended.filter(|_| change == Change::Status);
                    (change, ended.and_then(|id| state.subagents.outcome(&id)))
                };
                if change == Change::Status
                    && let Some((id, call)) = started
                {
                    self.subagent_started(id, call.as_deref()).await;
                }
                if let Some(outcome) = outcome {
                    self.subagent_ended(outcome).await;
                }
                self.subagents_changed(change);
            }
            Event::TurnStarted => {
                {
                    let mut state = lock(&self.state);
                    // The start of a turn that was asked for, which is under way already.
                    if state.busy {
                        return;
                    }
                    state.busy = true;
                    state.error = None;
                }
                self.own_turn = Some(OwnTurn { spoke: false });
                self.reporting = std::mem::take(&mut self.report_next);
                self.changed();
            }
            Event::TerminalOnly(names) => lock(&self.state).terminal_only = names,
            Event::Commands(commands) => {
                if let Some(offer) = &mut lock(&self.state).offer {
                    offer.commands = commands;
                }
            }
            Event::Model(model) => self.runs_on(model).await,
            Event::Effort(effort) => self.works_at(effort).await,
            Event::EffortSet {
                effort,
                outcome,
                reply,
            } => {
                let outcome = match outcome {
                    Err(error) => Err(error),
                    Ok(applied) => self.effort_set(effort, applied, reply.is_some()).await,
                };
                match reply {
                    Some(reply) => drop(reply.send(outcome)),
                    None => {
                        if let Err(error) = outcome {
                            warn!(%error, "the chosen reasoning level could not be set again");
                        }
                    }
                }
            }
            Event::Context(context) => self.counted(context).await,
            Event::Offer(offer) => {
                let outcome = offer.map(|offer| lock(&self.state).offer = Some(offer));
                for reply in self.waking.drain(..) {
                    let _ = reply.send(outcome.clone());
                }
            }
            Event::ModelSet {
                model,
                outcome,
                reply,
            } => {
                let outcome = match outcome {
                    Err(error) => Err(error),
                    Ok(name) => {
                        // A model asked for again at a start comes with its level.
                        if reply.is_some() {
                            self.model_changed(&model).await;
                        }
                        self.chosen_model = Some(model);
                        if let Some(name) = name {
                            lock(&self.state).model = Some(name);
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
            Event::Limits { outcome, reply } => {
                let outcome = match outcome {
                    Err(error) => Err(error),
                    Ok(limits) => {
                        if let Some(limits) = limits {
                            self.usage.answered(&limits).await;
                        }
                        Ok(())
                    }
                };
                if let Some(reply) = reply {
                    let _ = reply.send(outcome);
                }
            }
            Event::LimitsMoved(limits) => self.usage.noticed(&limits).await,
            Event::SubagentSaid { call, model, parts } => {
                let item = self.own_item(items_ran(&parts)).await;
                let change = {
                    let subagents = &mut lock(&self.state).subagents;
                    let named = model.map(|model| subagents.runs_on(&call, model));
                    match subagents.said(&call, parts, item) {
                        Change::None => named.unwrap_or(Change::None),
                        change => change,
                    }
                };
                self.subagents_changed(change);
            }
            Event::SubagentReturned { call, results } => {
                let change = lock(&self.state).subagents.returned(&call, results);
                self.subagents_changed(change);
            }
            Event::Said { model, parts } => {
                if let Some(model) = model {
                    self.runs_on(model).await;
                    // One question at a time is enough: the turn's end asks again.
                    if !self.agent.as_ref().is_some_and(Agent::context_asked) {
                        self.ask(Ask::Context).await;
                    }
                }
                for part in parts {
                    match part {
                        Part::Text(text) => {
                            lock(&self.state).draft.clear();
                            self.record(&text).await;
                        }
                        Part::Tool { id, tool } => self.record_tool(&id, &tool).await,
                    }
                }
                self.changed();
            }
            Event::Returned(results) => {
                let Some(session) = lock(&self.state).session.clone() else {
                    return;
                };
                for result in results {
                    lock(&self.state).subagents.call_returned(&result.id);
                    let output = shortened(result.output, OUTPUT_LENGTH);
                    let saved = self
                        .chat
                        .set_tool_output(&session.id, &result.id, &output, result.failed)
                        .await;
                    if let Err(err) = saved {
                        error!(%err, "could not save a tool's output");
                    }
                }
                self.changed();
            }
            Event::Approval(approval) => {
                lock(&self.state).approval = Some(approval);
                self.changed();
            }
            Event::TurnEnded { failed, text } => {
                // A turn the user stopped ends as a failed one, which it is not to them.
                let stopped = std::mem::take(&mut lock(&self.state).stopping);
                // A turn of the agent's own in which the manager said nothing.
                let empty = self.own_turn.take().is_some_and(|turn| !turn.spoke) && !failed;
                // Stopping was the user's own doing, so it leaves nothing to tell them,
                // and neither does an empty turn. Marked before the manager shows as
                // idle, so that whoever sees it idle sees the mark too.
                if !stopped && !empty {
                    let unread = if failed {
                        Unread::Failed
                    } else {
                        Unread::Finished
                    };
                    self.mark(unread).await;
                }
                // Recorded before the manager shows as idle, as the mark is.
                for ended in std::mem::take(&mut self.ended) {
                    self.record_end(ended).await;
                }
                let outcome = {
                    let mut state = lock(&self.state);
                    state.busy = false;
                    state.draft.clear();
                    state.approval = None;
                    // The agent stops them with the turn and says so; this is for one
                    // that would not.
                    if stopped {
                        state.subagents.stop_all(Utc::now());
                    }
                    // Either way the agent has the conversation on file by now.
                    if (!failed || stopped)
                        && let Some(session) = &mut state.session
                    {
                        session.saved = true;
                    }
                    if stopped {
                        "The user stopped me before I finished.".into()
                    } else if failed {
                        let error = text.unwrap_or_else(|| "The manager ran into an error.".into());
                        state.error = Some(error.clone());
                        format!("I ran into an error: {error}")
                    } else {
                        text.filter(|reply| !reply.trim().is_empty())
                            .unwrap_or_else(|| "Finished, with nothing to add.".into())
                    }
                };
                self.changed();
                if empty {
                    // The turn that reacts to the subagent's end is still to come.
                    self.report_next |= std::mem::take(&mut self.reporting);
                } else {
                    self.report(outcome);
                }
                self.ask(Ask::Context).await;
                self.ask_usage().await;
            }
        }
    }

    /// The agent's process exited or closed its output.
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

    async fn record(&mut self, body: &str) {
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        // Claude Code sometimes sends empty text; there is nothing to keep.
        if body.trim().is_empty() {
            return;
        }
        let starts_turn = self.speaks();
        let saved = self.chat.append_reply(&session.id, body, starts_turn);
        if let Err(err) = saved.await {
            error!(%err, "could not save a manager message");
        }
    }

    /// Notes that the manager says or does something. Answers whether it is the first
    /// time in a turn the agent started by itself: the message is then recorded as the
    /// turn's first, since no other message says that a turn starts there.
    fn speaks(&mut self) -> bool {
        match &mut self.own_turn {
            Some(turn) => !std::mem::replace(&mut turn.spoke, true),
            None => false,
        }
    }

    /// A subagent started. The message of the call that started it, if there is one,
    /// then names it.
    async fn subagent_started(&mut self, id: String, call: Option<&str>) {
        let session = lock(&self.state).session.clone();
        if let Some((session, call)) = session.zip(call)
            && let Err(err) = self.chat.set_started_subagent(&session.id, call, &id).await
        {
            error!(%err, "could not note which subagent a call started");
        }
        if self.reporting {
            self.owed.insert(id);
        }
    }

    /// A subagent ended. That is recorded in the conversation where the manager comes
    /// to react to it: at once, unless it ended in the background of a turn.
    async fn subagent_ended(&mut self, outcome: Outcome) {
        let (busy, stopping) = {
            let state = lock(&self.state);
            (state.busy, state.stopping)
        };
        if stopping && outcome.end == SubagentEnd::Stopped {
            // The user stopped the turn and every subagent with it, which they need
            // not be told once per subagent.
            self.owed.remove(&outcome.id);
        } else if busy && outcome.background {
            self.ended.push(outcome);
        } else {
            self.record_end(outcome).await;
        }
    }

    async fn record_end(&mut self, outcome: Outcome) {
        if self.owed.remove(&outcome.id) && outcome.background {
            self.report_next = true;
        }
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        let ended = EndedSubagent {
            id: &outcome.id,
            description: &outcome.description,
            item: outcome.item,
            model: outcome.model.as_deref(),
            end: outcome.end,
            report: &outcome.report,
        };
        if let Err(err) = self.chat.append_subagent_end(&session.id, ended).await {
            error!(%err, "could not save the end of a subagent");
        }
    }

    async fn record_tool(&mut self, id: &str, tool: &Tool) {
        let Some(session) = lock(&self.state).session.clone() else {
            return;
        };
        let call = ToolCall {
            id,
            name: &tool.name,
            input: &tool.input.to_string(),
            summary: &tool.summary(),
        };
        let starts_turn = self.speaks();
        let saved = self.chat.append_tool(&session.id, call, starts_turn);
        if let Err(err) = saved.await {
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

    async fn ask(&mut self, ask: Ask) {
        let Some(agent) = &mut self.agent else {
            return self.fail("The manager is not running.".into()).await;
        };
        if let Err(err) = agent.send(ask).await {
            self.fail(format!("Could not reach the manager: {err}"))
                .await;
        }
    }

    /// Starts the agent for this manager, or says why it could not.
    async fn spawn(&self, session: &Session) -> Result<Agent, String> {
        let (dir, prompt) = match self.scope {
            Scope::Root => (self.root_dir()?, format!("{PROMPT}\n{ROOT_PROMPT}")),
            Scope::Task(id) => {
                let unreadable = |err| format!("Could not read the task: {err}");
                let tasks = &self.folders.tasks;
                let task = tasks.find(&id.0.to_string()).await.map_err(unreadable)?;
                let dir = self.folders.of_task(&task).await.map_err(unreadable)?;
                (self.folders.prepare(dir)?, task_prompt(&task))
            }
            Scope::Standalone(_) => {
                let unreadable = |err| format!("Could not read the chat: {err}");
                let dir = self.folders.of(self.scope).await.map_err(unreadable)?;
                (self.folders.prepare(dir)?, CHAT_PROMPT.to_owned())
            }
        };

        let config = &self.folders.config;
        let agent = Agent::start(Launch {
            program: &config.program,
            dir: &dir,
            env: vec![
                ("SPOOL_ADDR", (&config.spool_addr).into()),
                // Lets `spool` tell who runs it: the root manager, a task's manager or a
                // standalone chat.
                (
                    "SPOOL_MANAGER",
                    match self.scope {
                        Scope::Root => "root".into(),
                        Scope::Task(id) => id.0.to_string().into(),
                        Scope::Standalone(id) => format!("chat:{}", id.0).into(),
                    },
                ),
                ("PATH", path_with_spool()),
            ],
            prompt: &prompt,
            session: &session.id,
            resume: session.saved,
        })?;
        info!(scope = ?self.scope, session = %session.id, resumed = session.saved, dir = %dir.display(), "manager started");
        Ok(agent)
    }

    /// The root manager's folder, with the user's notes file created on first use.
    fn root_dir(&self) -> Result<PathBuf, String> {
        let dir = self.folders.config.dir.clone();
        let prepared = std::fs::create_dir_all(&dir).and_then(|()| {
            let notes = dir.join(Agent::NOTES_FILE);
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
}

/// The next thing the agent says, nothing once its process has ended, or never if it is
/// not running.
async fn next_event(agent: &mut Option<Agent>) -> Option<Event> {
    match agent {
        Some(agent) => agent.next().await,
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

/// `text` cut to at most `length` characters, with a mark where it was cut.
fn shortened(text: String, length: usize) -> String {
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// What the chat offers of `offer`: the agent's commands that work in a chat, and
/// spoold's own way to clear the conversation.
fn commands_view(offer: &Offer, terminal_only: &[String]) -> CommandsView {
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
        .filter(|command| !terminal_only.contains(&command.name))
        .map(|command| CommandView {
            name: command.name.clone(),
            description: shortened(command.description.clone(), DESCRIPTION_LENGTH),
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
                name: model.name.clone(),
                description: model.description.clone(),
                resolved: model.resolved.clone(),
                efforts: model.efforts.clone(),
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
    let subagent = message.subagent_end.map(|end| ApiSubagentEnd {
        id: message.subagent_id.clone().unwrap_or_default(),
        description: message.subagent_description.clone().unwrap_or_default(),
        item_id: message.subagent_item_id.map(|id| id.0),
        model: message.subagent_model.clone(),
        status: match end {
            SubagentEnd::Finished => SubagentStatus::Finished,
            SubagentEnd::Failed => SubagentStatus::Failed,
            SubagentEnd::Stopped => SubagentStatus::Stopped,
        },
    });
    MessageView {
        id: message.id.0,
        role: match message.role {
            Role::User if message.from_queue => ApiRole::Queue,
            Role::User => ApiRole::User,
            Role::Manager => ApiRole::Manager,
            Role::Tool => ApiRole::Tool,
            Role::Peer if subagent.is_some() => ApiRole::Subagent,
            Role::Peer => ApiRole::Peer,
        },
        started_subagent: message.subagent_id.filter(|_| subagent.is_none()),
        subagent,
        starts_turn: message.starts_turn,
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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use spool_api::usage::UsageView;
    use spool_core::items::NewItem;
    use spool_core::requests::{NewRequest, Place, RequestService};
    use spool_core::settings::Settings;
    use spool_core::standalone::{NewStandalone, StandaloneChat};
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
        chats: StandaloneService,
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

        async fn chat(&self, dir: &Path, model: Option<&str>) -> StandaloneChat {
            let new = NewStandalone {
                dir: dir.to_string_lossy().into_owned(),
                model: model.map(str::to_owned),
            };
            self.chats.create(new).await.unwrap()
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
        let chats = StandaloneService::new(pool.clone());
        let folders = Folders::new(config, tasks.clone(), settings.clone(), chats.clone());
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
            chats,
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
            reported: Some("claude-test-0".into()),
            reported_effort: Some("max".into()),
            ..ManagerModel::default()
        };
        manager
            .chat
            .save_model(Scope::Root, &outdated)
            .await
            .unwrap();

        let manager = restarted(&manager).await;
        let view = manager.view().await.unwrap();
        assert_eq!(view.model.as_deref(), Some("claude-test-0"));
        assert_eq!(view.effort.as_deref(), Some("max"));

        manager.commands().await.unwrap();
        let current = |view: &ChatView| {
            view.model.as_deref() == Some("claude-test-1")
                && view.effort.as_deref() == Some("medium")
        };
        eventually(&manager, current).await;
    }

    /// The view once the manager works at `effort`.
    async fn at_effort(manager: &Manager, effort: Option<&str>) -> ChatView {
        eventually(manager, |view| view.effort.as_deref() == effort).await
    }

    #[tokio::test]
    async fn the_reasoning_level_is_known_before_the_first_message() {
        let manager = manager_running(FAKE_CLAUDE).await;
        assert_eq!(manager.view().await.unwrap().effort, None);

        let offered = manager.commands().await.unwrap();
        let view = at_effort(&manager, Some("medium")).await;
        assert!(view.messages.is_empty() && !view.busy);
        let efforts: Vec<_> = offered
            .models
            .iter()
            .map(|model| (model.value.as_str(), model.efforts.join(" ")))
            .collect();
        assert_eq!(
            efforts,
            [
                ("default", "low medium high xhigh max".to_owned()),
                ("quick", "low medium high".to_owned()),
                ("plain", String::new()),
            ]
        );

        // It is the manager's, not the conversation's, and is kept like the model.
        manager.new_conversation().await;
        let view = eventually(&manager, |view| view.messages.is_empty()).await;
        assert_eq!(view.effort.as_deref(), Some("medium"));
        let view = restarted(&manager).await.view().await.unwrap();
        assert_eq!(view.effort.as_deref(), Some("medium"));
    }

    #[tokio::test]
    async fn the_chosen_reasoning_level_is_kept_until_another_is_chosen() {
        let manager = manager_running(FAKE_CLAUDE).await;

        manager.set_effort(Some("high".into())).await.unwrap();
        let view = manager.view().await.unwrap();
        assert_eq!(view.effort.as_deref(), Some("high"));
        assert!(view.messages.is_empty());

        // A new Claude Code process is asked for the level again: after a crash and a
        // new conversation, and after a restart of spoold.
        manager.say("please crash".into()).await.unwrap();
        eventually(&manager, |view| view.error.is_some()).await;
        manager.new_conversation().await;
        eventually(&manager, |view| view.messages.is_empty()).await;
        manager.set_model("quick".into()).await.unwrap();
        at_effort(&manager, Some("high")).await;

        let manager = restarted(&manager).await;
        assert_eq!(
            manager.view().await.unwrap().effort.as_deref(),
            Some("high")
        );
        manager.commands().await.unwrap();
        // The fake Claude Code is at `low` on this model unless it is asked for more.
        manager.say("hello".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.effort.as_deref(), Some("high"));
        let kept = manager.chat.model(Scope::Root).await.unwrap();
        assert_eq!(kept.chosen_effort.as_deref(), Some("high"));

        // Back to whatever Claude Code picks for the model.
        manager.set_effort(None).await.unwrap();
        assert_eq!(manager.view().await.unwrap().effort.as_deref(), Some("low"));
        let kept = manager.chat.model(Scope::Root).await.unwrap();
        assert_eq!(
            (kept.chosen_effort, kept.reported_effort.as_deref()),
            (None, Some("low"))
        );
    }

    #[tokio::test]
    async fn a_reasoning_level_the_model_lacks_is_refused() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.set_effort(Some("low".into())).await.unwrap();
        let refused = |level: &str| {
            Err(Refusal::Claude(format!(
                "The model cannot work at the level {level}."
            )))
        };

        // Claude Code keeps the level it had when it does not know the new one.
        let set = manager.set_effort(Some("nonsense".into())).await;
        assert_eq!(set, refused("nonsense"));
        assert_eq!(manager.view().await.unwrap().effort.as_deref(), Some("low"));

        // It lowers one the model lacks to the highest it has; the choice that stood is
        // put back.
        manager.set_model("quick".into()).await.unwrap();
        let set = manager.set_effort(Some("max".into())).await;
        assert_eq!(set, refused("max"));
        at_effort(&manager, Some("low")).await;
        let kept = manager.chat.model(Scope::Root).await.unwrap();
        assert_eq!(kept.chosen_effort.as_deref(), Some("low"));

        manager.set_model("plain".into()).await.unwrap();
        at_effort(&manager, None).await;
        let set = manager.set_effort(Some("high".into())).await;
        assert_eq!(set, refused("high"));
    }

    #[tokio::test]
    async fn a_change_of_model_keeps_the_reasoning_level_the_new_model_has() {
        let manager = manager_running(FAKE_CLAUDE).await;
        let chosen = async |manager: &Manager| {
            let kept = manager.chat.model(Scope::Root).await.unwrap();
            kept.chosen_effort
        };

        manager.set_effort(Some("high".into())).await.unwrap();
        manager.set_model("quick".into()).await.unwrap();
        let view = at_effort(&manager, Some("high")).await;
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));
        assert_eq!(chosen(&manager).await.as_deref(), Some("high"));

        manager.set_model("default".into()).await.unwrap();
        manager.set_effort(Some("max".into())).await.unwrap();
        // The new model lacks `max`: the choice is dropped for the model's own level,
        // `low`, rather than the nearest one, `high`.
        manager.set_model("quick".into()).await.unwrap();
        at_effort(&manager, Some("low")).await;
        assert_eq!(chosen(&manager).await, None);

        // Without a choice, the level is each model's own.
        manager.set_model("default".into()).await.unwrap();
        at_effort(&manager, Some("medium")).await;
        manager.set_model("plain".into()).await.unwrap();
        at_effort(&manager, None).await;
        assert_eq!(chosen(&manager).await, None);
    }

    #[tokio::test]
    async fn the_reasoning_level_cannot_change_during_a_reply() {
        let manager = manager_running(FAKE_CLAUDE).await;
        manager.say("delete the old task".into()).await.unwrap();
        eventually(&manager, |view| view.approval.is_some()).await;

        let set = manager.set_effort(Some("high".into())).await;

        assert_eq!(set, Err(Refusal::Busy));
        assert_eq!(
            manager.view().await.unwrap().effort.as_deref(),
            Some("medium")
        );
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
            [
                "deploy", "review", "model", "effort", "fast", "vim", "clear"
            ]
        );
        let [deploy, review, _, effort, fast, _, clear] = &offered.commands[..] else {
            panic!("seven commands");
        };
        // Its levels depend on the model, so they are not choices of the command.
        assert!(effort.choices.is_empty());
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
            [
                ("default", "Default (recommended)"),
                ("quick", "Quick"),
                ("plain", "Plain")
            ]
        );
        let view = manager.view().await.unwrap();
        assert!(view.messages.is_empty() && !view.busy);

        // The first turn tells which commands only work in a terminal.
        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && view.messages.len() == 3).await;
        let offered = manager.commands().await.unwrap();
        assert_eq!(
            names(&offered),
            ["deploy", "review", "model", "effort", "fast", "clear"]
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
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 6).await;

        // What the subagents did is not the manager's doing: only how each ended is kept,
        // with its report, where it ended.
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
                (ApiRole::Subagent, "It printed hi."),
                (ApiRole::Subagent, ""),
                (ApiRole::Manager, "Both are back."),
            ]
        );
        let ends: Vec<_> = view.messages[3..5]
            .iter()
            .map(|message| message.subagent.as_ref().unwrap())
            .map(|end| (end.id.as_str(), end.description.as_str(), end.status))
            .collect();
        assert_eq!(
            ends,
            [
                ("a1", "Run echo hi", SubagentStatus::Finished),
                ("a2", "Run false", SubagentStatus::Failed),
            ]
        );
        // Each call names the subagent it started, and nothing else does.
        let started: Vec<_> = view
            .messages
            .iter()
            .map(|message| message.started_subagent.as_deref())
            .collect();
        assert_eq!(started, [None, Some("a1"), Some("a2"), None, None, None]);
        assert!(view.messages.iter().all(|message| !message.starts_turn));
        let call = view.messages[2].tool.as_ref().unwrap();
        assert_eq!(call.output.as_deref(), Some("The subagent failed."));
        assert!(call.failed);
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));
        // The subagents ran on a model of their own, which their ends keep.
        let end = view.messages[3].subagent.as_ref().unwrap();
        assert_eq!(end.model.as_deref(), Some("claude-subagent-1"));
        assert_eq!(view.subagents[0].model, end.model);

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
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 9).await;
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
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 6).await;
        assert_eq!(
            subagents(&view),
            [("Watch the build", SubagentStatus::Finished)]
        );
        // It ended in the background of the user's turn, so that is told after the turn.
        assert_eq!(
            transcript(&view)[4..],
            [(ApiRole::Manager, "It is."), (ApiRole::Subagent, "")]
        );
        assert_eq!(
            view.subagents[0].steps[0].tool.output.as_deref(),
            Some("built")
        );
        assert!(!busy(&rig).await);
    }

    #[tokio::test]
    async fn a_subagent_shows_the_model_asked_for_then_the_one_it_runs_on() {
        let manager = manager_running(FAKE_CLAUDE).await;

        manager
            .say("start a cheaper subagent".into())
            .await
            .unwrap();
        let view = eventually(&manager, |view| !view.busy && !view.subagents.is_empty()).await;
        assert_eq!(view.subagents[0].model.as_deref(), Some("quick"));

        manager.say("is it renamed?".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 6).await;
        assert_eq!(
            view.subagents[0].model.as_deref(),
            Some("claude-quick-test")
        );
        let end = view.messages[5].subagent.as_ref().unwrap();
        assert_eq!(end.model.as_deref(), Some("claude-quick-test"));
        assert_eq!(view.model.as_deref(), Some("claude-test-1"));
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
        // The second never wrote anything, and no model was asked for it.
        let models = view
            .subagents
            .iter()
            .map(|subagent| subagent.model.as_deref());
        assert_eq!(
            models.collect::<Vec<_>>(),
            [Some("claude-subagent-1"), None]
        );
        // The user stopped them: the conversation does not tell them so once for each.
        assert!(
            view.messages
                .iter()
                .all(|message| message.role != ApiRole::Subagent)
        );
    }

    #[tokio::test]
    async fn a_subagent_that_ends_in_the_background_gets_a_turn_of_the_managers_own() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let export = rig.task("export", Some(&new_folder())).await;
        let billing = rig.task("billing", Some(&new_folder())).await;
        let new = NewItem {
            title: "endpoint".into(),
            task: export.id.0.to_string(),
        };
        rig.items.create(new).await.unwrap();
        let scope = Scope::Task(export.id);
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let manager = rig.managers.get(scope).await.unwrap();
        let other = rig.managers.get(Scope::Task(billing.id)).await.unwrap();
        let ask = || String::from("start both in the background");

        // The root manager asks one task's manager, the user the other's.
        manager.hear(ask(), Scope::Root).await.unwrap();
        other.say(ask()).await.unwrap();
        // The first subagent has ended, and Claude Code has started a turn about it.
        let view = eventually(&manager, |view| {
            view.busy
                && view
                    .messages
                    .last()
                    .is_some_and(|last| last.role == ApiRole::Subagent)
        })
        .await;

        assert_eq!(view.messages.len(), 5);
        let end = view.messages[4].subagent.as_ref().unwrap();
        assert_eq!(view.messages[4].body, "The endpoint is in.");
        assert_eq!((end.id.as_str(), end.item_id), ("e1", Some(1)));
        assert_eq!(end.status, SubagentStatus::Finished);
        assert_eq!(manager.say("hello".into()).await, Err(Refusal::Busy));
        rig.managers.seen(scope).await.unwrap();

        let done = |view: &ChatView| {
            !view.busy
                && view
                    .messages
                    .last()
                    .is_some_and(|last| last.body == "The other one failed.")
        };
        let view = eventually(&manager, done).await;
        // The second ended during the turn about the first, and is told after it.
        assert_eq!(
            transcript(&view)[3..],
            [
                (ApiRole::Manager, "Started."),
                (ApiRole::Subagent, "The endpoint is in."),
                (ApiRole::Tool, "spool done 1"),
                (ApiRole::Manager, "The endpoint is in."),
                (ApiRole::Subagent, ""),
                (ApiRole::Manager, "The other one failed."),
            ]
        );
        assert_eq!(
            view.messages[7].subagent.as_ref().unwrap().status,
            SubagentStatus::Failed
        );
        // Nothing else says where the turns nobody asked for start.
        let starts: Vec<_> = view
            .messages
            .iter()
            .map(|message| message.starts_turn)
            .collect();
        assert_eq!(
            starts,
            [false, false, false, false, false, true, false, false, true]
        );
        assert_eq!(
            unread(&rig.managers, scope).await,
            Some(ApiUnread::Finished)
        );

        // The root manager hears how each turn ended that came of what it asked for,
        // and nothing of the other task's.
        eventually(&other, done).await;
        let reported = |view: &ChatView| -> Vec<(Option<i64>, String)> {
            let peers = view
                .messages
                .iter()
                .filter(|message| message.role == ApiRole::Peer);
            peers
                .map(|message| (message.from_task, message.body.clone()))
                .collect()
        };
        let heard = eventually(&root, |view| reported(view).len() == 3).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let from = Some(export.id.0);
        assert_eq!(
            reported(&heard),
            [
                (from, "Started.".into()),
                (from, "The endpoint is in.".into()),
                (from, "The other one failed.".into()),
            ]
        );
        assert_eq!(reported(&root.view().await.unwrap()).len(), 3);
    }

    #[tokio::test]
    async fn a_turn_nobody_asked_for_never_leaves_the_manager_stuck() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let manager = rig.managers.get(Scope::Root).await.unwrap();
        let said = |view: &ChatView, text: &str| {
            view.messages.last().is_some_and(|last| last.body == text)
        };

        // An empty turn leaves nothing behind: no message and nothing to read.
        manager.say("reply, then nothing".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && said(view, "Soon.")).await;
        rig.managers.seen(Scope::Root).await.unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let view = manager.view().await.unwrap();
        assert!(!view.busy);
        assert_eq!(view.messages.len(), 2);
        assert_eq!(unread(&rig.managers, Scope::Root).await, None);

        // A reply without the start of a turn is kept like any other.
        manager.say("reply, then go on".into()).await.unwrap();
        let view = eventually(&manager, |view| !view.busy && said(view, "One more thing.")).await;
        assert_eq!(view.messages.len(), 5);

        // A turn that never ends can be stopped, like one that was asked for.
        manager.say("reply, then hang".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && said(view, "Soon.")).await;
        eventually(&manager, |view| view.busy).await;
        assert_eq!(manager.say("hello".into()).await, Err(Refusal::Busy));
        manager.stop().await.unwrap();
        eventually(&manager, |view| !view.busy).await;
        manager.say("hello".into()).await.unwrap();
        eventually(&manager, |view| !view.busy && said(view, "On it.")).await;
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
        let view = eventually(&manager, |view| !view.busy && view.messages.len() == 9).await;
        assert_eq!(items(&view), [Some(1), Some(2), None]);
        assert_eq!(view.subagents[2].status, SubagentStatus::Running);
        // They ended in the background of a turn, so their ends come after it, each
        // with its item.
        assert_eq!(view.messages[6].body, "Two are done.");
        let ended: Vec<_> = view.messages[7..]
            .iter()
            .map(|message| message.subagent.as_ref().unwrap().item_id)
            .collect();
        assert_eq!(ended, [Some(1), Some(2)]);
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

    const CHAT_TOLD: &str =
        "You work inside spool, a workflow manager, as a standalone chat: the user opened you in";

    #[tokio::test]
    async fn a_standalone_chat_runs_in_its_folder_as_itself_on_the_model_chosen_for_it() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let folder = new_folder();
        let chat = rig.chat(&folder, Some("quick")).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        let standalone = rig.managers.get(Scope::Standalone(chat.id)).await.unwrap();
        assert_eq!(standalone.view().await.unwrap().model, None);

        standalone.say("who are you?".into()).await.unwrap();
        let view = eventually(&standalone, |view| !view.busy && view.messages.len() == 2).await;

        let dir = folder.to_string_lossy();
        assert_eq!(
            view.messages[1].body,
            format!("chat:{} in {dir}: {CHAT_TOLD}", chat.id.0)
        );
        assert_eq!(view.dir, dir);
        assert_eq!(view.model.as_deref(), Some("claude-quick-test"));

        // It is the user's own: the root manager hears nothing of its turns.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(root.view().await.unwrap().messages.is_empty());
        root.say("who are you?".into()).await.unwrap();
        let view = eventually(&root, |view| !view.busy && view.messages.len() == 2).await;
        let reply = &view.messages[1].body;
        assert!(reply.starts_with("root in "), "{reply}");
        assert!(!reply.contains("standalone"), "{reply}");
    }

    #[tokio::test]
    async fn a_standalone_chat_is_listed_with_its_markers_until_it_is_closed() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let chat = rig.chat(&new_folder(), None).await;
        let scope = Scope::Standalone(chat.id);
        let standalone = rig.managers.get(scope).await.unwrap();

        standalone.say("hello".into()).await.unwrap();
        eventually(&standalone, |view| !view.busy && view.messages.len() == 3).await;
        let statuses = rig.managers.statuses().await.unwrap();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].task_id, None);
        assert_eq!(statuses[0].chat_id, Some(chat.id.0));
        assert_eq!(statuses[0].unread, Some(ApiUnread::Finished));

        rig.chats.set_closed(chat.id, true).await.unwrap();
        rig.managers.stop(scope).await;
        assert!(rig.managers.statuses().await.unwrap().is_empty());
        let closed = standalone.view().await;
        assert!(
            matches!(closed, Err(spool_core::Error::ChatClosed(_))),
            "{closed:?}"
        );

        // Reopened, it has its conversation back, and its mark.
        rig.chats.set_closed(chat.id, false).await.unwrap();
        let reopened = rig.managers.get(scope).await.unwrap();
        assert_eq!(reopened.view().await.unwrap().messages.len(), 3);
        assert_eq!(
            unread(&rig.managers, scope).await,
            Some(ApiUnread::Finished)
        );
        reopened.say("where are you?".into()).await.unwrap();
        let view = eventually(&reopened, |view| !view.busy && view.messages.len() == 5).await;
        assert!(view.messages[4].body.ends_with(&chat.dir), "{view:?}");
    }

    #[tokio::test]
    async fn a_standalone_chat_is_answered_through_the_queue_and_reopened_for_it() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let chat = rig.chat(&new_folder(), None).await;
        let scope = Scope::Standalone(chat.id);
        rig.chats.set_closed(chat.id, true).await.unwrap();

        rig.handle("which branch?", Raiser::Manager(scope), Some("main"))
            .await;

        assert_eq!(rig.chats.find(chat.id).await.unwrap().closed_at, None);
        let standalone = rig.managers.get(scope).await.unwrap();
        let view = eventually(&standalone, |view| !view.busy && view.messages.len() == 3).await;
        assert_eq!(view.messages[0].role, ApiRole::Queue);
        assert_eq!(
            view.messages[0].body,
            r#"Queue item "which branch?" handled by the user with note: main"#
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        let root = rig.managers.get(Scope::Root).await.unwrap();
        assert!(root.view().await.unwrap().messages.is_empty());
    }

    #[tokio::test]
    async fn a_deleted_standalone_chat_leaves_nothing() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let chat = rig.chat(&new_folder(), Some("quick")).await;
        let scope = Scope::Standalone(chat.id);
        let standalone = rig.managers.get(scope).await.unwrap();
        standalone.say("hello".into()).await.unwrap();
        eventually(&standalone, |view| !view.busy && view.messages.len() == 3).await;

        rig.chats.delete(chat.id).await.unwrap();
        rig.managers.stop(scope).await;

        assert!(rig.managers.statuses().await.unwrap().is_empty());
        let gone = rig.managers.get(scope).await.unwrap().view().await;
        assert!(
            matches!(gone, Err(spool_core::Error::ChatNotFound(_))),
            "{gone:?}"
        );
        let chat_service = &rig.managers.chat;
        assert!(chat_service.current_session(scope).await.unwrap().is_none());
        assert_eq!(
            chat_service.model(scope).await.unwrap(),
            ManagerModel::default()
        );
    }

    #[tokio::test]
    async fn a_standalone_chat_whose_folder_is_gone_says_so() {
        let rig = managers_running(FAKE_CLAUDE).await;
        let chat = rig
            .chat(Path::new("/spool-test/no/such/folder"), None)
            .await;
        let standalone = rig.managers.get(Scope::Standalone(chat.id)).await.unwrap();

        standalone.say("hello".into()).await.unwrap();
        let view = eventually(&standalone, |view| view.error.is_some()).await;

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
}
