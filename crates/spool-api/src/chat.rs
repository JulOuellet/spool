use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Query parameters of the chat routes: which manager is meant.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatScope {
    /// The ref or id of a task, for that task's manager. Absent for the root manager.
    pub task: Option<String>,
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
    pub created_at: DateTime<Utc>,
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
    /// How full the conversation's context is; `null` until Claude Code has counted it,
    /// which it does once the manager has replied.
    pub context: Option<ContextView>,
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

/// What a manager's Claude Code offers in the chat, as Claude Code itself reports it.
/// Two commands are not for sending as messages: `model` is answered with
/// `POST /chat/model`, and `clear` is spoold's own, for `POST /chat/conversations`.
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
}

/// The model a manager should run on from now on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetModel {
    /// A `value` of one of the manager's models.
    pub model: String,
}

/// What a manager is doing right now. Managers that have not been spoken to since spoold
/// started are idle and not listed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ManagerStatus {
    /// The task whose manager it is; `null` for the root manager.
    pub task_id: Option<i64>,
    pub busy: bool,
    /// Whether it is waiting for the user to approve something.
    pub asking: bool,
}

/// Payload of the `chat_changed` event: whose conversation changed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ChatChanged {
    /// The task whose manager it is; `null` for the root manager.
    pub task_id: Option<i64>,
}

/// Payload of the `chat_delta` event: the next piece of the reply being written.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatDelta {
    pub task_id: Option<i64>,
    pub text: String,
}
