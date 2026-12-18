//! What a manager's worker sees of the agent it runs: what it can ask of it (`Ask`)
//! and what it hears back (`Event`), in spoold's own terms. How those travel to and from
//! a process is an adapter's affair. `claude` is the only one, and nothing outside this
//! module can name it.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use serde_json::Value;
use spool_api::chat::SubagentStatus;
use spool_core::chat::{ContextUsage, NewImage};
use spool_core::usage::Limit;

use super::{Reply, shortened};

mod claude;

/// The agent that managers run. With a second adapter this becomes an enum of them, with
/// the same `start`, `send` and `next`.
pub(super) type Agent = claude::Claude;

const SUMMARY_LENGTH: usize = 300;

/// What an agent's process is started with.
pub(super) struct Launch<'a> {
    pub(super) program: &'a OsStr,
    pub(super) dir: &'a Path,
    pub(super) env: Vec<(&'static str, OsString)>,
    /// The manager's instructions, on top of the agent's own.
    pub(super) prompt: &'a str,
    pub(super) session: &'a str,
    /// Whether the agent has the session on file, to go on with it rather than create it.
    pub(super) resume: bool,
}

/// What the worker asks of a running agent. Nothing but `Turn` reaches a model.
pub(super) enum Ask {
    /// What someone says to the manager, which starts a turn.
    Turn { text: String, images: Vec<NewImage> },
    /// The user's answer to an `Event::Approval`.
    Answer { approval: Approval, allow: bool },
    /// Abandon the turn. It still ends with an `Event::TurnEnded`.
    Interrupt,
    /// Answered with `Event::Offer`.
    Offer,
    /// Answered with `Event::Model` and `Event::Effort`, as far as the agent can say.
    Model,
    /// Answered with `Event::ModelSet`, which hands `reply` back.
    SetModel { model: String, reply: Option<Reply> },
    /// Sets the reasoning level, or with none goes back to the one the agent picks by
    /// itself. Answered with `Event::EffortSet`, which hands `reply` back.
    SetEffort {
        effort: Option<String>,
        reply: Option<Reply>,
    },
    /// Answered with `Event::Context`, or not at all while the agent cannot count.
    Context,
    /// Answered with `Event::Limits`, which hands `reply` back.
    Limits { reply: Option<Reply> },
}

/// What an agent tells the worker.
#[derive(Debug)]
pub(super) enum Event {
    /// The next piece of the reply being written.
    Delta(String),
    /// A finished message of the manager's own, with the model that wrote it unless the
    /// agent wrote it itself.
    Said {
        model: Option<String>,
        parts: Vec<Part>,
    },
    /// What the manager's own tool calls returned.
    Returned(Vec<ToolResult>),
    /// The agent will not use a tool before the user has agreed.
    Approval(Approval),
    /// A turn starts: one that an `Ask::Turn` asked for, or one the agent starts by
    /// itself, as it may when a subagent in the background has ended.
    TurnStarted,
    TurnEnded {
        failed: bool,
        /// The reply, or what went wrong.
        text: Option<String>,
    },
    /// The model the agent runs on.
    Model(String),
    ModelSet {
        /// As it was asked for.
        model: String,
        /// The model's full name if the agent gave one, or why it refused.
        outcome: Result<Option<String>, String>,
        reply: Option<Reply>,
    },
    /// The reasoning level the agent works at; none for a model that has no levels.
    Effort(Option<String>),
    EffortSet {
        /// As it was asked for.
        effort: Option<String>,
        /// The level the agent works at now, which is not the one asked for when it did
        /// not take it, or why it refused.
        outcome: Result<Option<String>, String>,
        reply: Option<Reply>,
    },
    /// The commands and models of this session, or why the agent could not tell.
    Offer(Result<Offer, String>),
    /// The session's commands, when they changed.
    Commands(Vec<SlashCommand>),
    /// The names of the commands that only work in a terminal.
    TerminalOnly(Vec<String>),
    Context(ContextUsage),
    Limits {
        /// Every limit of the plan, none for an account without one; nothing when the
        /// agent could not read them this time, in which case what is kept still stands.
        outcome: Result<Option<Vec<Limit>>, String>,
        reply: Option<Reply>,
    },
    /// The limits whose figures moved during a turn.
    LimitsMoved(Vec<Limit>),
    Subagent(SubagentNews),
    /// What the subagent started by the manager's tool call `call` wrote, with the model
    /// that wrote it unless the agent wrote it itself. It is not part of the manager's
    /// conversation.
    SubagentSaid {
        call: String,
        model: Option<String>,
        parts: Vec<Part>,
    },
    /// What the tools of that subagent returned.
    SubagentReturned {
        call: String,
        results: Vec<ToolResult>,
    },
}

/// One piece of a message: text, or a call to a tool.
#[derive(Debug)]
pub(super) enum Part {
    Text(String),
    Tool { id: String, tool: Tool },
}

/// A use of one of the agent's tools.
#[derive(Debug)]
pub(super) struct Tool {
    pub(super) name: String,
    pub(super) input: Value,
    /// The command line, when the tool runs one in a shell.
    pub(super) command: Option<String>,
}

impl Tool {
    /// What the call does, in one line: the command of a shell, the input otherwise.
    pub(super) fn summary(&self) -> String {
        let text = match &self.command {
            Some(command) => command.clone(),
            None => format!("{} {}", self.name, self.input),
        };
        shortened(text, SUMMARY_LENGTH)
    }
}

#[derive(Debug)]
pub(super) struct ToolResult {
    /// The id of the call, as in `Part::Tool`.
    pub(super) id: String,
    pub(super) output: String,
    pub(super) failed: bool,
}

#[derive(Debug)]
pub(super) struct Approval {
    /// The agent's name for its question.
    pub(super) id: String,
    pub(super) tool: Tool,
}

#[derive(Debug)]
pub(super) struct Offer {
    pub(super) commands: Vec<SlashCommand>,
    pub(super) models: Vec<Model>,
}

#[derive(Debug)]
pub(super) struct SlashCommand {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) argument_hint: String,
}

#[derive(Debug)]
pub(super) struct Model {
    /// What to ask for with `Ask::SetModel`.
    pub(super) value: String,
    pub(super) name: String,
    pub(super) description: String,
    /// The model's full name, when `value` is another name for it.
    pub(super) resolved: Option<String>,
    /// The reasoning levels to ask for with `Ask::SetEffort`, lowest first; none for a
    /// model without levels.
    pub(super) efforts: Vec<String>,
}

/// What an agent says of a subagent, which it names by `id`.
#[derive(Debug)]
pub(super) enum SubagentNews {
    Started {
        id: String,
        /// The manager's tool call that started it.
        call: Option<String>,
        description: String,
        /// The model the manager asked for, in its own words, if it asked for one. The
        /// one the subagent runs on comes with what it says.
        model: Option<String>,
    },
    /// Sent each time the subagent uses a tool.
    Progress { id: String, usage: SubagentUsage },
    Ended {
        id: String,
        status: SubagentStatus,
        /// Left out for a subagent that was stopped.
        usage: Option<SubagentUsage>,
    },
}

#[derive(Debug)]
pub(super) struct SubagentUsage {
    pub(super) tokens: u64,
    pub(super) tool_uses: u64,
}
