use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Query parameters of the chat routes: which chat is meant. The root manager's without
/// any; naming both a task and a standalone chat is refused.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatScope {
    /// The ref or id of a task, for that task's manager.
    pub task: Option<String>,
    /// The id of a standalone chat.
    pub chat: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessage {
    /// May be empty when there are images.
    pub body: String,
    /// The image files attached by the user (PNG, JPEG, GIF or WebP), each in base64.
    /// Left out of what one manager tells another.
    #[serde(default)]
    pub images: Vec<String>,
}

/// The user's answer to the pending approval.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AnswerApproval {
    pub allow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Manager,
    Tool,
    /// Said by another manager: the root manager in a task's conversation, a task's
    /// manager in the root manager's.
    Peer,
    /// Said by the user through the queue: a request this manager raised was handled.
    Queue,
    /// A subagent of the manager ended; the body is what it reported, which may be empty.
    Subagent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageView {
    pub id: i64,
    pub role: Role,
    pub body: String,
    /// For a tool message, the tool call itself. Absent on messages recorded before
    /// tool calls were kept.
    pub tool: Option<ToolCall>,
    /// For a peer message: the task whose manager said it; `null` for the root manager,
    /// and for a task that has since been deleted.
    pub from_task: Option<i64>,
    /// The ids of the images attached to a user message, each served by
    /// `GET /chat/images/{id}`.
    pub images: Vec<i64>,
    /// For a subagent message: the subagent that ended.
    pub subagent: Option<SubagentEnd>,
    /// For the tool message of a call that started a subagent: that subagent's id, as in
    /// `SubagentEnd` and `SubagentView`.
    pub started_subagent: Option<String>,
    /// Whether this is the first thing the manager said or did in a turn that nobody
    /// asked for: Claude Code starts one when a subagent in the background ends.
    pub starts_turn: bool,
    pub created_at: DateTime<Utc>,
}

/// A subagent that ended, as the conversation records it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentEnd {
    /// Claude Code's id for it, as in `SubagentView`.
    pub id: String,
    /// What it was for, as the manager put it when starting it.
    pub description: String,
    /// The item of the manager's task it worked on, when that was known and the item
    /// still exists.
    pub item_id: Option<i64>,
    /// The model it ran on, as in `SubagentView`; absent when that was never known and
    /// on the ends recorded before models were.
    pub model: Option<String>,
    /// Never `running`.
    pub status: SubagentStatus,
}

/// A use of one of Claude Code's tools. The input's shape depends on the tool: a
/// `command` for Bash, `file_path`, `old_string` and `new_string` for Edit, and so on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub name: String,
    pub input: serde_json::Value,
    /// What the tool returned; absent until it has, and on a call awaiting approval.
    pub output: Option<String>,
    pub failed: bool,
}

/// Something the manager wants to do and may not do without the user's consent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalView {
    pub tool: ToolCall,
    /// What it would do, in one line, such as the command it would run.
    pub summary: String,
}

/// The current conversation with the manager.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatView {
    /// The folder the manager runs in.
    pub dir: String,
    pub messages: Vec<MessageView>,
    /// Whether the manager is working on a reply.
    pub busy: bool,
    /// The part of the reply written so far.
    pub draft: String,
    pub approval: Option<ApprovalView>,
    pub error: Option<String>,
    /// The model the manager runs on, as its Claude Code last said; `null` for a manager
    /// whose Claude Code never ran.
    pub model: Option<String>,
    /// The reasoning level the manager works at, as its Claude Code last said, such as
    /// `high`; `null` while that is unknown and for a model that has no levels.
    pub effort: Option<String>,
    /// How full the conversation's context is; `null` until Claude Code has counted it,
    /// which it does once the manager has replied.
    pub context: Option<ContextView>,
    /// The subagents of the manager's Claude Code, oldest first: those running, and those
    /// that ended in the last minutes and since the last message to the manager. They
    /// are not part of the conversation and are not kept across a restart of spoold.
    pub subagents: Vec<SubagentView>,
}

/// The size of a conversation's context, in tokens, as Claude Code last counted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextView {
    /// The tokens the conversation takes up.
    pub tokens: i64,
    /// The size of the window it has to fit in. Claude Code summarises a conversation
    /// shortly before it is full.
    pub window: i64,
}

/// A subagent the manager started with Claude Code's `Agent` tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentView {
    /// Claude Code's id for it.
    pub id: String,
    /// What it is for, as the manager put it when starting it.
    pub description: String,
    /// The item of the manager's task it works on, when that is known: named at the
    /// start of the description (`#12 ...`) or by a `spool start`, `done` or `block` it
    /// ran, which counts for more.
    pub item_id: Option<i64>,
    /// The model it runs on: the full name Claude Code gives with the subagent's first
    /// reply (`claude-haiku-4-5`). Until then, the name the manager asked for in the
    /// `Agent` call (`haiku`), if it asked for one. Absent when neither is known.
    pub model: Option<String>,
    pub status: SubagentStatus,
    pub started_at: DateTime<Utc>,
    /// Absent while it runs.
    pub ended_at: Option<DateTime<Utc>>,
    /// Claude Code's count for the subagent: the size of its latest request to the model
    /// (everything it has read and written so far, cached or not) plus the reply. Not a
    /// sum over its requests. Absent until its first reply, and when it is stopped before.
    pub tokens: Option<u64>,
    /// How many tools it has used.
    pub tool_uses: u64,
    /// Its latest tool calls, oldest first.
    pub steps: Vec<StepView>,
    /// The last thing it wrote, when it wrote anything besides using tools.
    pub last_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Running,
    Finished,
    Failed,
    /// Interrupted with its manager, or gone with the Claude Code process.
    Stopped,
}

/// One tool call of a subagent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepView {
    /// Claude Code's id for the call.
    pub id: String,
    pub tool: ToolCall,
    /// What it does, in one line.
    pub summary: String,
}

/// What a manager's Claude Code offers in the chat, as Claude Code itself reports it.
/// Three commands are not for sending as messages: `model` is answered with
/// `POST /chat/model`, `effort` with `POST /chat/effort`, and `clear` is spoold's own, for
/// `POST /chat/conversations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandsView {
    pub commands: Vec<CommandView>,
    /// The models `POST /chat/model` accepts.
    pub models: Vec<ModelView>,
}

/// A slash command: sent as a message that starts with `/` and its name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandView {
    /// Without the slash.
    pub name: String,
    pub description: String,
    /// What may follow the name, in Claude Code's words, such as `[on|off]`; empty when
    /// nothing does.
    pub argument_hint: String,
    /// The arguments to pick from, when the hint is nothing but a list of them.
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelView {
    /// What to ask for: an alias such as `opus`, or a full model name.
    pub value: String,
    pub name: String,
    pub description: String,
    /// The full name of the model the value stands for, as `ChatView::model` reports it.
    pub resolved: Option<String>,
    /// The reasoning levels the model can work at, lowest first, which `POST /chat/effort`
    /// accepts while it is the manager's model; empty for a model without levels.
    pub efforts: Vec<String>,
}

/// The model a manager should run on from now on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetModel {
    /// A `value` of one of the manager's models.
    pub model: String,
}

/// The reasoning level a manager should work at from now on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetEffort {
    /// One of the `efforts` of the manager's model, or `null` to go back to the level
    /// Claude Code picks for the model by itself.
    pub effort: Option<String>,
}

/// What a manager, or a standalone chat, is doing right now, and whether its chat holds
/// something the user has not seen. Those that have not been spoken to since spoold
/// started are idle, and listed only when their chat is unread. A closed standalone chat
/// is never listed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagerStatus {
    /// The task whose manager it is; `null` for the root manager and for a standalone
    /// chat.
    pub task_id: Option<i64>,
    /// The standalone chat it is, which is no manager; `null` for a manager.
    #[serde(default)]
    pub chat_id: Option<i64>,
    /// Whether it is working on a reply or has a subagent running.
    pub busy: bool,
    /// Whether it is waiting for the user to approve something.
    pub asking: bool,
    /// The items its running subagents work on, as far as that is known.
    pub items: Vec<i64>,
    /// What happened in its chat while the user was not reading it; `null` once
    /// `POST /chat/seen` has said that the user did.
    pub unread: Option<Unread>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unread {
    /// The manager finished a turn.
    Finished,
    /// A turn ended in an error.
    Failed,
}

/// Payload of the `chat_changed` event: whose conversation changed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ChatChanged {
    /// The task whose manager it is; `null` for the root manager and for a standalone
    /// chat.
    pub task_id: Option<i64>,
    /// The standalone chat it is; `null` for a manager.
    #[serde(default)]
    pub chat_id: Option<i64>,
}

/// Payload of the `chat_delta` event: the next piece of the reply being written.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatDelta {
    pub task_id: Option<i64>,
    #[serde(default)]
    pub chat_id: Option<i64>,
    pub text: String,
}
