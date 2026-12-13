//! The subagents of one manager's Claude Code: which are running, what each is doing and
//! how the others ended. Kept in memory only, since they are gone with the process.
//!
//! Claude Code 2.1 announces a subagent with `system` lines (`task_started`,
//! `task_progress`, `task_notification`) and passes on the subagent's own `assistant` and
//! `user` lines, marked with the id of the `Agent` tool call that started it.
//!
//! A subagent may be linked to the board item it works on. Two things name the item: the
//! description the manager gave (`#12 Add the export endpoint`) and the `spool start`,
//! `spool done` or `spool block` the subagent runs. Whether the named item exists and
//! belongs to the manager's task is for the caller to check: only checked items come in.

use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;
use spool_api::chat::{StepView, SubagentStatus, SubagentView, ToolCall};
use spool_core::items::ItemId;

use super::agent::claude::protocol::Block;
use super::{ToolResult, describe, shortened};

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
const SHELL_TOOL: &str = "Bash";
const SHELLS: [&str; 3] = ["sh", "bash", "zsh"];
/// The `spool` commands that say which item is being worked on.
const ITEM_COMMANDS: [&str; 3] = ["start", "done", "block"];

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

impl TaskLine {
    /// The item a starting subagent's description names, such as 12 in
    /// `#12 Add the export endpoint`.
    pub(super) fn described_item(&self) -> Option<i64> {
        match self {
            TaskLine::TaskStarted { description, .. } => item_in_description(description),
            _ => None,
        }
    }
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
    link: Option<Link>,
    status: SubagentStatus,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    tokens: Option<u64>,
    tool_uses: u64,
    steps: VecDeque<Step>,
    last_message: Option<String>,
}

/// How a subagent is known to work on an item.
#[derive(Clone, Copy)]
enum Link {
    /// The manager named the item in the description.
    Described(ItemId),
    /// The subagent ran a `spool` command on the item. That is what happened, whatever
    /// the manager announced, so it replaces `Described` and is never replaced.
    Ran(ItemId),
}

struct Step {
    id: String,
    name: String,
    input: Value,
    output: Option<String>,
    failed: bool,
}

impl Subagents {
    /// `described` is the item the line's description names, once checked.
    pub(super) fn task_line(
        &mut self,
        line: TaskLine,
        described: Option<ItemId>,
        now: DateTime<Utc>,
    ) -> Change {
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
                    link: described.map(Link::Described),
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
    /// `ran` is the item a `spool` command among them names, once checked.
    pub(super) fn said(&mut self, parent: &str, blocks: Vec<Block>, ran: Option<ItemId>) -> Change {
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
        if let Some(item) = ran
            && !matches!(subagent.link, Some(Link::Ran(_)))
        {
            if subagent.item() != Some(item) {
                change = Change::Status;
            }
            subagent.link = Some(Link::Ran(item));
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

    /// The items the running subagents work on.
    pub(super) fn running_items(&self) -> Vec<ItemId> {
        self.list
            .iter()
            .filter(|subagent| subagent.status == SubagentStatus::Running)
            .filter_map(Subagent::item)
            .collect()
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
    fn item(&self) -> Option<ItemId> {
        self.link.map(|link| match link {
            Link::Described(item) | Link::Ran(item) => item,
        })
    }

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
            item_id: self.item().map(|item| item.0),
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

/// The items that the `spool` commands among a subagent's tool calls name, in order.
pub(super) fn items_ran(blocks: &[Block]) -> Vec<i64> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolUse { name, input, .. } if name == SHELL_TOOL => {
                item_in_command(input["command"].as_str()?)
            }
            _ => None,
        })
        .collect()
}

fn item_in_description(description: &str) -> Option<i64> {
    let rest = description.trim_start().strip_prefix('#')?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    // `#12abc` is not an id followed by a title.
    if rest[end..].starts_with(char::is_alphanumeric) {
        return None;
    }
    rest[..end].parse().ok()
}

/// The item that the first `spool start`, `spool done` or `spool block` of a shell
/// command line names. The line is not parsed the way a shell would: it is cut at
/// everything that ends a command (`&&`, `;`, `|`, brackets, new lines), quotes are
/// dropped, and a piece counts only when it starts with `spool`.
fn item_in_command(line: &str) -> Option<i64> {
    line.split(['&', ';', '|', '\n', '(', ')', '{', '}', '`'])
        .find_map(item_in_simple_command)
}

fn item_in_simple_command(command: &str) -> Option<i64> {
    let words: Vec<&str> = command
        .split_whitespace()
        .map(|word| word.trim_matches(['"', '\'']))
        // Variables set for the command (`SPOOL_ADDR=... spool`) and options (`--json`).
        .filter(|word| !word.contains('=') && !word.starts_with("--"))
        .collect();
    let words = match words.as_slice() {
        // `bash -c 'spool start 12'`
        [shell, flag, rest @ ..] if SHELLS.contains(shell) && flag.ends_with('c') => rest,
        words => words,
    };
    match words {
        [program, command, id, ..]
            if (*program == "spool" || program.ends_with("/spool"))
                && ITEM_COMMANDS.contains(command)
                && id.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            id.parse().ok()
        }
        _ => None,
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

        let shell = subagents.task_line(started("b1", "local_bash"), None, now);
        assert_eq!(shell, Change::None);
        assert_eq!(
            subagents.task_line(started("a1", AGENT_TASK), None, now),
            Change::Status
        );
        assert_eq!(
            subagents.task_line(started("a1", AGENT_TASK), None, now),
            Change::None
        );
        assert_eq!(
            subagents.task_line(ended("b1", "completed"), None, now),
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
        subagents.task_line(started("a1", AGENT_TASK), None, now);

        for n in 0..STEPS + 2 {
            let call = Block::ToolUse {
                id: format!("t{n}"),
                name: "Bash".into(),
                input: json!({ "command": format!("echo {n}") }),
            };
            assert_eq!(
                subagents.said("call-a1", vec![call], None),
                Change::Progress
            );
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
        subagents.said("call-a1", vec![text, Block::Other], None);
        assert_eq!(
            subagents.views(now)[0].last_message.as_deref(),
            Some("Nearly there.")
        );
        let report = Block::ToolUse {
            id: "t9".into(),
            name: REPORT_TOOL.into(),
            input: json!({ "message": "All done." }),
        };
        subagents.said("call-a1", vec![report], None);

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
            subagents.task_line(started(id, AGENT_TASK), None, start);
        }
        let progress = line(json!({
            "subtype": "task_progress", "task_id": "a2",
            "usage": { "total_tokens": 17863, "tool_uses": 1, "duration_ms": 1387 },
        }));
        assert_eq!(subagents.task_line(progress, None, start), Change::Progress);

        let done = line(json!({
            "subtype": "task_notification", "task_id": "a1", "status": "completed",
            "usage": { "total_tokens": 21289, "tool_uses": 2, "duration_ms": 3611 },
        }));
        assert_eq!(subagents.task_line(done, None, start), Change::Status);
        subagents.task_line(ended("a2", "failed"), None, start);
        subagents.task_line(ended("a3", "stopped"), None, start);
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

    #[test]
    fn a_description_names_its_item_at_the_start() {
        let described = |description: &str| {
            line(json!({
                "subtype": "task_started", "task_id": "a1", "description": description,
            }))
            .described_item()
        };

        assert_eq!(described("#12 Add the export endpoint"), Some(12));
        assert_eq!(described(" #12: Add the export endpoint"), Some(12));
        assert_eq!(described("#12"), Some(12));
        assert_eq!(described("Add the export endpoint (#12)"), None);
        assert_eq!(described("12 Add the export endpoint"), None);
        assert_eq!(described("#12th attempt"), None);
        assert_eq!(described("# 12 Add the export endpoint"), None);
        assert_eq!(described("#99999999999999999999 Too long for an id"), None);
        assert_eq!(ended("a1", "completed").described_item(), None);
    }

    #[test]
    fn a_spool_command_names_its_item() {
        for (command, item) in [
            ("spool start 12", Some(12)),
            ("spool done 12", Some(12)),
            ("spool block 12", Some(12)),
            ("cd api && spool start 12", Some(12)),
            ("cargo test; spool done 12 2>&1 | tail -1", Some(12)),
            ("git status\nspool start 12\n", Some(12)),
            ("(cd api; spool start 12)", Some(12)),
            ("spool start '12'", Some(12)),
            ("spool start \"12\"", Some(12)),
            ("bash -c 'spool block 12'", Some(12)),
            ("spool --json start 12", Some(12)),
            (
                "SPOOL_ADDR=127.0.0.1:7999 /usr/bin/spool start 12",
                Some(12),
            ),
            // The first one counts.
            ("spool done 12 && spool start 13", Some(12)),
            ("spool todo 12", None),
            ("spool enqueue 12 --note 'start 13'", None),
            ("spool task done 12", None),
            ("spool start", None),
            ("spool start DATA-1", None),
            ("spool start $ITEM", None),
            ("spool start -12", None),
            ("spool start 12abc", None),
            ("echo spool start 12", None),
            ("echo 'run spool start 12 first'", None),
            ("# spool start 12", None),
            ("myspool start 12", None),
            ("grep -rn 'spool start' docs", None),
        ] {
            assert_eq!(item_in_command(command), item, "{command}");
        }

        let call = |tool: &str, command: &str| Block::ToolUse {
            id: "t1".into(),
            name: tool.into(),
            input: json!({ "command": command }),
        };
        let blocks = [
            call("Read", "spool start 1"),
            call("Bash", "ls"),
            call("Bash", "spool start 2"),
            Block::Other,
            call("Bash", "spool done 3"),
        ];
        assert_eq!(items_ran(&blocks), [2, 3]);
    }

    #[test]
    fn what_a_subagent_ran_outranks_its_description() {
        let now = Utc::now();
        let mut subagents = Subagents::default();
        let item = |subagents: &Subagents, n: usize| subagents.views(now)[n].item_id;
        let ran = |subagents: &mut Subagents, task: &str, id: i64| {
            subagents.said(&format!("call-{task}"), vec![], Some(ItemId(id)))
        };
        subagents.task_line(started("a1", AGENT_TASK), Some(ItemId(1)), now);
        subagents.task_line(started("a2", AGENT_TASK), Some(ItemId(1)), now);
        subagents.task_line(started("a3", AGENT_TASK), None, now);
        assert_eq!(item(&subagents, 0), Some(1));
        assert_eq!(item(&subagents, 2), None);

        // The described item again is nothing new; another one replaces it.
        assert_eq!(ran(&mut subagents, "a1", 1), Change::None);
        assert_eq!(ran(&mut subagents, "a2", 2), Change::Status);
        assert_eq!(ran(&mut subagents, "a3", 2), Change::Status);
        // Only the first command links.
        for task in ["a1", "a2", "a3"] {
            assert_eq!(ran(&mut subagents, task, 3), Change::None);
        }
        assert_eq!(subagents.running_items(), [ItemId(1), ItemId(2), ItemId(2)]);

        // An ended subagent keeps its item, which is no longer worked on.
        subagents.task_line(ended("a1", "completed"), None, now);
        subagents.task_line(ended("a2", "failed"), None, now);
        assert_eq!(subagents.running_items(), [ItemId(2)]);
        assert_eq!(item(&subagents, 0), Some(1));
        assert_eq!(item(&subagents, 1), Some(2));
    }
}
