//! The subagents of one manager's Claude Code: which are running, what each is doing and
//! how the others ended. Kept in memory only, since they are gone with the process.
//!
//! Claude Code 2.1 announces a subagent with `system` lines (`task_started`,
//! `task_progress`, `task_notification`) and passes on the subagent's own `assistant` and
//! `user` lines, marked with the id of the `Agent` tool call that started it.

use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;
use spool_api::chat::{StepView, SubagentStatus, SubagentView, ToolCall};

use super::{Block, ToolResult, describe, shortened};

const STEPS: usize = 5;
const STEP_OUTPUT_LENGTH: usize = 2_000;
const MESSAGE_LENGTH: usize = 1_000;
/// How long a subagent that ended is still listed, unless a message to the manager
/// clears it before. The app shows it for less, except while the user is reading it.
const LINGER: TimeDelta = TimeDelta::minutes(5);
// Claude Code also announces the shell commands it runs in the background this way.
const AGENT_TASK: &str = "local_agent";
// The tool a subagent hands its report to the manager with, as its `message`.
const REPORT_TOOL: &str = "SubagentHandback";

/// A `system` line about a task of Claude Code, of which a subagent is one kind.
#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(super) enum TaskLine {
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
    total_tokens: u64,
    tool_uses: u64,
}

/// What a line changed, which decides how soon clients are told.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    None,
    /// More of the same: a step, a result, a count.
    Progress,
    /// A subagent started or ended.
    Status,
}

#[derive(Default)]
pub(super) struct Subagents {
    /// Oldest first.
    list: Vec<Subagent>,
}

struct Subagent {
    task_id: String,
    tool_use_id: Option<String>,
    description: String,
    status: SubagentStatus,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    tokens: Option<u64>,
    tool_uses: u64,
    steps: VecDeque<Step>,
    last_message: Option<String>,
}

struct Step {
    id: String,
    name: String,
    input: Value,
    output: Option<String>,
    failed: bool,
}

impl Subagents {
    pub(super) fn task_line(&mut self, line: TaskLine, now: DateTime<Utc>) -> Change {
        match line {
            TaskLine::TaskStarted {
                task_id,
                task_type,
                tool_use_id,
                description,
            } => {
                if task_type.as_deref() != Some(AGENT_TASK) || self.find(&task_id).is_some() {
                    return Change::None;
                }
                self.forget_ended_before(now - LINGER);
                self.list.push(Subagent {
                    task_id,
                    tool_use_id,
                    description,
                    status: SubagentStatus::Running,
                    started_at: now,
                    ended_at: None,
                    tokens: None,
                    tool_uses: 0,
                    steps: VecDeque::new(),
                    last_message: None,
                });
                Change::Status
            }
            TaskLine::TaskProgress { task_id, usage } => match self.find(&task_id) {
                Some(subagent) => {
                    subagent.count(usage);
                    Change::Progress
                }
                None => Change::None,
            },
            TaskLine::TaskNotification {
                task_id,
                status,
                usage,
            } => match self.find(&task_id) {
                Some(subagent) => {
                    if let Some(usage) = usage {
                        subagent.count(usage);
                    }
                    subagent.end(
                        match status.as_str() {
                            "completed" => SubagentStatus::Finished,
                            "failed" => SubagentStatus::Failed,
                            _ => SubagentStatus::Stopped,
                        },
                        now,
                    );
                    Change::Status
                }
                None => Change::None,
            },
            TaskLine::Other => Change::None,
        }
    }

    /// What the subagent started by the tool call `parent` wrote: text and tool calls.
    pub(super) fn said(&mut self, parent: &str, blocks: Vec<Block>) -> Change {
        let Some(subagent) = self.started_by(parent) else {
            return Change::None;
        };
        let mut change = Change::None;
        for block in blocks {
            match block {
                Block::Text { text } if !text.trim().is_empty() => subagent.say(text),
                Block::ToolUse { name, input, .. } if name == REPORT_TOOL => {
                    match input["message"].as_str() {
                        Some(report) => subagent.say(report.to_owned()),
                        None => continue,
                    }
                }
                Block::ToolUse { id, name, input } => {
                    if subagent.steps.len() == STEPS {
                        subagent.steps.pop_front();
                    }
                    subagent.steps.push_back(Step {
                        id,
                        name,
                        input,
                        output: None,
                        failed: false,
                    });
                }
                _ => continue,
            }
            change = Change::Progress;
        }
        change
    }

    /// What the tools of the subagent started by the tool call `parent` returned.
    pub(super) fn returned(&mut self, parent: &str, results: Vec<ToolResult>) -> Change {
        let Some(subagent) = self.started_by(parent) else {
            return Change::None;
        };
        let mut change = Change::None;
        for result in results {
            if let Some(step) = subagent.steps.iter_mut().find(|step| step.id == result.id) {
                step.output = Some(shortened(result.output, STEP_OUTPUT_LENGTH));
                step.failed = result.failed;
                change = Change::Progress;
            }
        }
        change
    }

    /// Ends the subagents still running, which their Claude Code no longer runs.
    pub(super) fn stop_all(&mut self, now: DateTime<Utc>) {
        for subagent in &mut self.list {
            if subagent.status == SubagentStatus::Running {
                subagent.end(SubagentStatus::Stopped, now);
            }
        }
    }

    pub(super) fn forget_ended(&mut self) {
        self.list
            .retain(|subagent| subagent.status == SubagentStatus::Running);
    }

    pub(super) fn any_running(&self) -> bool {
        self.list
            .iter()
            .any(|subagent| subagent.status == SubagentStatus::Running)
    }

    /// The running subagents and those that ended a moment ago.
    pub(super) fn views(&self, now: DateTime<Utc>) -> Vec<SubagentView> {
        self.list
            .iter()
            .filter(|subagent| subagent.ended_at.is_none_or(|ended| ended > now - LINGER))
            .map(Subagent::view)
            .collect()
    }

    fn forget_ended_before(&mut self, time: DateTime<Utc>) {
        self.list
            .retain(|subagent| subagent.ended_at.is_none_or(|ended| ended > time));
    }

    fn find(&mut self, task_id: &str) -> Option<&mut Subagent> {
        self.list
            .iter_mut()
            .find(|subagent| subagent.task_id == task_id)
    }

    fn started_by(&mut self, tool_use_id: &str) -> Option<&mut Subagent> {
        self.list
            .iter_mut()
            .find(|subagent| subagent.tool_use_id.as_deref() == Some(tool_use_id))
    }
}

impl Subagent {
    fn say(&mut self, text: String) {
        self.last_message = Some(shortened(text, MESSAGE_LENGTH));
    }

    fn count(&mut self, usage: TaskUsage) {
        self.tokens = Some(usage.total_tokens);
        self.tool_uses = usage.tool_uses;
    }

    fn end(&mut self, status: SubagentStatus, now: DateTime<Utc>) {
        self.status = status;
        self.ended_at = Some(now);
    }

    fn view(&self) -> SubagentView {
        SubagentView {
            id: self.task_id.clone(),
            description: self.description.clone(),
            status: self.status,
            started_at: self.started_at,
            ended_at: self.ended_at,
            tokens: self.tokens,
            tool_uses: self.tool_uses,
            steps: self.steps.iter().map(Step::view).collect(),
            last_message: self.last_message.clone(),
        }
    }
}

impl Step {
    fn view(&self) -> StepView {
        StepView {
            id: self.id.clone(),
            summary: describe(&self.name, &self.input),
            tool: ToolCall {
                name: self.name.clone(),
                input: self.input.clone(),
                output: self.output.clone(),
                failed: self.failed,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn line(value: Value) -> TaskLine {
        serde_json::from_value(value).unwrap()
    }

    fn started(task_id: &str, task_type: &str) -> TaskLine {
        line(json!({
            "subtype": "task_started", "task_id": task_id, "tool_use_id": format!("call-{task_id}"),
            "description": "Look around", "task_type": task_type,
        }))
    }

    fn ended(task_id: &str, status: &str) -> TaskLine {
        line(json!({ "subtype": "task_notification", "task_id": task_id, "status": status }))
    }

    #[test]
    fn only_agents_are_listed_and_each_once() {
        let now = Utc::now();
        let mut subagents = Subagents::default();

        let shell = subagents.task_line(started("b1", "local_bash"), now);
        assert_eq!(shell, Change::None);
        assert_eq!(
            subagents.task_line(started("a1", AGENT_TASK), now),
            Change::Status
        );
        assert_eq!(
            subagents.task_line(started("a1", AGENT_TASK), now),
            Change::None
        );
        assert_eq!(
            subagents.task_line(ended("b1", "completed"), now),
            Change::None
        );

        let views = subagents.views(now);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].status, SubagentStatus::Running);
        assert_eq!(views[0].tokens, None);
    }

    #[test]
    fn the_latest_steps_are_kept_with_what_they_returned() {
        let now = Utc::now();
        let mut subagents = Subagents::default();
        subagents.task_line(started("a1", AGENT_TASK), now);

        for n in 0..STEPS + 2 {
            let call = Block::ToolUse {
                id: format!("t{n}"),
                name: "Bash".into(),
                input: json!({ "command": format!("echo {n}") }),
            };
            assert_eq!(subagents.said("call-a1", vec![call]), Change::Progress);
        }
        let result = |id: &str| ToolResult {
            id: id.into(),
            output: "x".repeat(STEP_OUTPUT_LENGTH + 10),
            failed: true,
        };
        // The first step is no longer kept, and nobody was started by `call-a2`.
        assert_eq!(
            subagents.returned("call-a1", vec![result("t0")]),
            Change::None
        );
        assert_eq!(
            subagents.returned("call-a2", vec![result("t6")]),
            Change::None
        );
        assert_eq!(
            subagents.returned("call-a1", vec![result("t6")]),
            Change::Progress
        );
        let text = Block::Text {
            text: "Nearly there.".into(),
        };
        subagents.said("call-a1", vec![text, Block::Other]);
        assert_eq!(
            subagents.views(now)[0].last_message.as_deref(),
            Some("Nearly there.")
        );
        let report = Block::ToolUse {
            id: "t9".into(),
            name: REPORT_TOOL.into(),
            input: json!({ "message": "All done." }),
        };
        subagents.said("call-a1", vec![report]);

        let view = &subagents.views(now)[0];
        assert_eq!(view.steps.len(), STEPS);
        assert_eq!(view.steps[0].summary, "echo 2");
        let last = &view.steps[STEPS - 1].tool;
        assert!(last.failed);
        assert_eq!(
            last.output.as_ref().unwrap().chars().count(),
            STEP_OUTPUT_LENGTH + 1
        );
        assert_eq!(view.last_message.as_deref(), Some("All done."));
    }

    #[test]
    fn an_ended_subagent_is_listed_for_a_moment_with_its_last_count() {
        let start = Utc::now();
        let mut subagents = Subagents::default();
        for id in ["a1", "a2", "a3", "a4"] {
            subagents.task_line(started(id, AGENT_TASK), start);
        }
        let progress = line(json!({
            "subtype": "task_progress", "task_id": "a2",
            "usage": { "total_tokens": 17863, "tool_uses": 1, "duration_ms": 1387 },
        }));
        assert_eq!(subagents.task_line(progress, start), Change::Progress);

        let done = line(json!({
            "subtype": "task_notification", "task_id": "a1", "status": "completed",
            "usage": { "total_tokens": 21289, "tool_uses": 2, "duration_ms": 3611 },
        }));
        assert_eq!(subagents.task_line(done, start), Change::Status);
        subagents.task_line(ended("a2", "failed"), start);
        subagents.task_line(ended("a3", "stopped"), start);
        let later = start + TimeDelta::seconds(5);
        subagents.stop_all(later);

        let views = subagents.views(later);
        let statuses: Vec<_> = views.iter().map(|view| view.status).collect();
        assert_eq!(
            statuses,
            [
                SubagentStatus::Finished,
                SubagentStatus::Failed,
                SubagentStatus::Stopped,
                SubagentStatus::Stopped,
            ]
        );
        assert_eq!((views[0].tokens, views[0].tool_uses), (Some(21289), 2));
        assert_eq!(views[0].ended_at, Some(start));
        assert_eq!((views[1].tokens, views[1].tool_uses), (Some(17863), 1));
        assert_eq!(views[3].ended_at, Some(later));
        assert!(!subagents.any_running());

        // The one that ended last is the last to go.
        let views = subagents.views(start + LINGER + TimeDelta::seconds(1));
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].id, "a4");
        subagents.forget_ended();
        assert!(subagents.views(later).is_empty());
    }
}
