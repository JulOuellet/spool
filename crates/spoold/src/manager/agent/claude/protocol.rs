//! The lines Claude Code writes in its streaming JSON mode. Only the parts spoold uses are
//! described; every other kind of line or block lands in an `Other` variant and is ignored.

use serde::Deserialize;
use serde_json::Value;

use crate::manager::subagents::TaskLine;
use crate::usage::RateLimitInfo;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(in crate::manager) enum Output {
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
pub(in crate::manager) enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(in crate::manager) enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
pub(in crate::manager) struct AssistantMessage {
    // `<synthetic>` on the messages Claude Code writes itself.
    pub(in crate::manager) model: Option<String>,
    pub(in crate::manager) content: Vec<Block>,
}

#[derive(Deserialize)]
pub(in crate::manager) struct UserMessage {
    pub(in crate::manager) content: Value,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(in crate::manager) enum Block {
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
pub(in crate::manager) struct Answer {
    pub(in crate::manager) request_id: String,
    /// Why not, when Claude Code refused.
    pub(in crate::manager) error: Option<String>,
    #[serde(default)]
    pub(in crate::manager) response: Value,
}

/// Claude Code's answer to `get_context_usage`, of which this is the part spoold uses.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::manager) struct ContextAnswer {
    pub(in crate::manager) total_tokens: i64,
    /// The window Claude Code keeps the conversation within, which can be smaller than
    /// the model's.
    pub(in crate::manager) max_tokens: i64,
}

/// Claude Code's answer to `initialize`, of which this is the part spoold uses.
#[derive(Deserialize)]
pub(in crate::manager) struct Offer {
    #[serde(default)]
    pub(in crate::manager) commands: Vec<SlashCommand>,
    #[serde(default)]
    pub(in crate::manager) models: Vec<Model>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::manager) struct SlashCommand {
    pub(in crate::manager) name: String,
    #[serde(default)]
    pub(in crate::manager) description: String,
    /// A shorter description, which the long ones come with.
    pub(in crate::manager) menu_description: Option<String>,
    #[serde(default)]
    pub(in crate::manager) argument_hint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::manager) struct Model {
    pub(in crate::manager) value: String,
    pub(in crate::manager) display_name: Option<String>,
    pub(in crate::manager) description: Option<String>,
    pub(in crate::manager) resolved_model: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(in crate::manager) enum ControlRequest {
    CanUseTool {
        tool_name: String,
        input: Value,
    },
    #[serde(other)]
    Other,
}
