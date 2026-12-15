//! The lines Claude Code writes in its streaming JSON mode. Only the parts spoold uses are
//! described; every other kind of line or block lands in an `Other` variant and is ignored.

use serde::Deserialize;
use serde_json::Value;

use super::usage::RateLimitInfo;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Output {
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
        notice: Option<Notice>,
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
pub(super) enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
pub(super) struct AssistantMessage {
    // `<synthetic>` on the messages Claude Code writes itself.
    pub(super) model: Option<String>,
    pub(super) content: Vec<Block>,
}

#[derive(Deserialize)]
pub(super) struct UserMessage {
    pub(super) content: Value,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Block {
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
pub(super) struct Answer {
    pub(super) request_id: String,
    /// Why not, when Claude Code refused.
    pub(super) error: Option<String>,
    #[serde(default)]
    pub(super) response: Value,
}

/// Claude Code's answer to `get_context_usage`, of which this is the part spoold uses.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ContextAnswer {
    pub(super) total_tokens: i64,
    /// The window Claude Code keeps the conversation within, which can be smaller than
    /// the model's.
    pub(super) max_tokens: i64,
}

/// Claude Code's answer to `initialize`, of which this is the part spoold uses.
#[derive(Deserialize)]
pub(super) struct Offer {
    #[serde(default)]
    pub(super) commands: Vec<SlashCommand>,
    #[serde(default)]
    pub(super) models: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SlashCommand {
    pub(super) name: String,
    #[serde(default)]
    pub(super) description: String,
    /// A shorter description, which the long ones come with.
    pub(super) menu_description: Option<String>,
    #[serde(default)]
    pub(super) argument_hint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Model {
    pub(super) value: String,
    pub(super) display_name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) resolved_model: Option<String>,
    /// Left out for a model without reasoning levels.
    #[serde(default)]
    pub(super) supported_effort_levels: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(super) enum ControlRequest {
    CanUseTool {
        tool_name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}

/// What a `system` line with a subtype says: that a turn starts, or something about a
/// task of Claude Code, of which a subagent is one kind.
#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(super) enum Notice {
    /// Written at the start of every turn, also of those Claude Code starts by itself:
    /// it does when a task in the background has ended.
    Init,
    TaskStarted {
        task_id: String,
        task_type: Option<String>,
        /// The manager's `Agent` tool call.
        tool_use_id: Option<String>,
        #[serde(default)]
        description: String,
    },
    /// Written each time the subagent uses a tool.
    TaskProgress { task_id: String, usage: TaskUsage },
    TaskNotification {
        task_id: String,
        /// `completed`, `failed` or `stopped`.
        status: String,
        /// Left out for a task that was stopped.
        usage: Option<TaskUsage>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
pub(super) struct TaskUsage {
    pub(super) total_tokens: u64,
    pub(super) tool_uses: u64,
}
