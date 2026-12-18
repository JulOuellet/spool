//! The subagents of one manager's agent: which are running, what each is doing and how
//! the others ended. Kept in memory only, since they are gone with the process.
//!
//! A subagent may be linked to the board item it works on. Two things name the item: the
//! description the manager gave (`#12 Add the export endpoint`) and the `spool start`,
//! `spool done` or `spool block` the subagent runs. Whether the named item exists and
//! belongs to the manager's task is for the caller to check: only checked items come in.

use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use spool_api::chat::{StepView, SubagentStatus, SubagentView, ToolCall};
use spool_core::chat::SubagentEnd;
use spool_core::items::ItemId;

use super::agent::{Part, SubagentNews, SubagentUsage, Tool, ToolResult};
use super::shortened;

const STEPS: usize = 5;
const STEP_OUTPUT_LENGTH: usize = 2_000;
const MESSAGE_LENGTH: usize = 1_000;
// What a subagent last wrote is its report to the manager, which can be a long one; the
// conversation keeps the beginning.
const REPORT_LENGTH: usize = 20_000;
/// How long a subagent that ended is still listed, unless a message to the manager
/// clears it before. The app shows it for less, except while the user is reading it.
const LINGER: TimeDelta = TimeDelta::minutes(5);
const SHELLS: [&str; 3] = ["sh", "bash", "zsh"];
/// The `spool` commands that say which item is being worked on.
const ITEM_COMMANDS: [&str; 3] = ["start", "done", "block"];

/// What an event changed, which decides how soon clients are told.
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
    /// The model the manager asked for, in its words.
    asked_model: Option<String>,
    /// The model that wrote its latest message, by its full name.
    model: Option<String>,
    link: Option<Link>,
    status: SubagentStatus,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    tokens: Option<u64>,
    tool_uses: u64,
    steps: VecDeque<Step>,
    last_message: Option<String>,
    /// Whether the call that started it has returned while it ran: the manager no longer
    /// waits for it, so it works in the background.
    detached: bool,
}

/// How a subagent ended, for the conversation to record.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) item: Option<ItemId>,
    /// The model it ran on, or the one asked for if it never wrote anything.
    pub(super) model: Option<String>,
    pub(super) end: SubagentEnd,
    /// The last thing it wrote, which is what it tells the manager; empty if nothing.
    pub(super) report: String,
    /// Whether it ended in the background, which the manager's agent reacts to with a
    /// turn of its own once it is idle.
    pub(super) background: bool,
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
    tool: Tool,
    output: Option<String>,
    failed: bool,
}

impl Subagents {
    /// `described` is the item the description of a starting subagent names, once checked.
    pub(super) fn heard(
        &mut self,
        news: SubagentNews,
        described: Option<ItemId>,
        now: DateTime<Utc>,
    ) -> Change {
        match news {
            SubagentNews::Started {
                id,
                call,
                description,
                model,
            } => {
                if self.find(&id).is_some() {
                    return Change::None;
                }
                self.forget_ended_before(now - LINGER);
                self.list.push(Subagent {
                    task_id: id,
                    tool_use_id: call,
                    description,
                    asked_model: model,
                    model: None,
                    link: described.map(Link::Described),
                    status: SubagentStatus::Running,
                    started_at: now,
                    ended_at: None,
                    tokens: None,
                    tool_uses: 0,
                    steps: VecDeque::new(),
                    last_message: None,
                    detached: false,
                });
                Change::Status
            }
            SubagentNews::Progress { id, usage } => match self.find(&id) {
                Some(subagent) => {
                    subagent.count(usage);
                    Change::Progress
                }
                None => Change::None,
            },
            SubagentNews::Ended { id, status, usage } => match self.find(&id) {
                // One that already ended, as when its agent was let go of, ends once.
                Some(subagent) if subagent.status == SubagentStatus::Running => {
                    if let Some(usage) = usage {
                        subagent.count(usage);
                    }
                    subagent.end(status, now);
                    Change::Status
                }
                _ => Change::None,
            },
        }
    }

    /// How the subagent `id` ended, if it is known and has.
    pub(super) fn outcome(&self, id: &str) -> Option<Outcome> {
        let subagent = self.list.iter().find(|subagent| subagent.task_id == id)?;
        let end = match subagent.status {
            SubagentStatus::Running => return None,
            SubagentStatus::Finished => SubagentEnd::Finished,
            SubagentStatus::Failed => SubagentEnd::Failed,
            SubagentStatus::Stopped => SubagentEnd::Stopped,
        };
        Some(Outcome {
            id: subagent.task_id.clone(),
            description: subagent.description.clone(),
            item: subagent.item(),
            model: subagent.model().map(str::to_owned),
            end,
            report: subagent.last_message.clone().unwrap_or_default(),
            background: subagent.detached,
        })
    }

    /// The manager's tool call `call` returned. A subagent it started that still runs
    /// goes on in the background.
    pub(super) fn call_returned(&mut self, call: &str) {
        if let Some(subagent) = self.started_by(call)
            && subagent.status == SubagentStatus::Running
        {
            subagent.detached = true;
        }
    }

    /// What the subagent started by the tool call `parent` wrote: text and tool calls.
    /// `ran` is the item a `spool` command among them names, once checked.
    pub(super) fn said(&mut self, parent: &str, parts: Vec<Part>, ran: Option<ItemId>) -> Change {
        let Some(subagent) = self.started_by(parent) else {
            return Change::None;
        };
        let mut change = Change::None;
        for part in parts {
            match part {
                Part::Text(text) => subagent.say(text),
                Part::Tool { id, tool } => {
                    if subagent.steps.len() == STEPS {
                        subagent.steps.pop_front();
                    }
                    subagent.steps.push_back(Step {
                        id,
                        tool,
                        output: None,
                        failed: false,
                    });
                }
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

    /// The model that wrote a message of the subagent started by the tool call `parent`.
    pub(super) fn runs_on(&mut self, parent: &str, model: String) -> Change {
        match self.started_by(parent) {
            Some(subagent) if subagent.model.as_ref() != Some(&model) => {
                subagent.model = Some(model);
                Change::Progress
            }
            _ => Change::None,
        }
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

    /// Ends the subagents still running, which their agent no longer runs.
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

    fn model(&self) -> Option<&str> {
        self.model.as_deref().or(self.asked_model.as_deref())
    }

    fn say(&mut self, text: String) {
        self.last_message = Some(shortened(text, REPORT_LENGTH));
    }

    fn count(&mut self, usage: SubagentUsage) {
        self.tokens = Some(usage.tokens);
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
            model: self.model().map(str::to_owned),
            status: self.status,
            started_at: self.started_at,
            ended_at: self.ended_at,
            tokens: self.tokens,
            tool_uses: self.tool_uses,
            steps: self.steps.iter().map(Step::view).collect(),
            last_message: self
                .last_message
                .clone()
                .map(|message| shortened(message, MESSAGE_LENGTH)),
        }
    }
}

impl Step {
    fn view(&self) -> StepView {
        StepView {
            id: self.id.clone(),
            summary: self.tool.summary(),
            tool: ToolCall {
                name: self.tool.name.clone(),
                input: self.tool.input.clone(),
                output: self.output.clone(),
                failed: self.failed,
            },
        }
    }
}

/// The item a starting subagent's description names, such as 12 in
/// `#12 Add the export endpoint`.
pub(super) fn described_item(news: &SubagentNews) -> Option<i64> {
    match news {
        SubagentNews::Started { description, .. } => item_in_description(description),
        _ => None,
    }
}

/// The items that the `spool` commands among a subagent's tool calls name, in order.
pub(super) fn items_ran(parts: &[Part]) -> Vec<i64> {
    parts
        .iter()
        .filter_map(|part| match part {
            Part::Tool { tool, .. } => item_in_command(tool.command.as_deref()?),
            Part::Text(_) => None,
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

    fn started(task_id: &str) -> SubagentNews {
        SubagentNews::Started {
            id: task_id.into(),
            call: Some(format!("call-{task_id}")),
            description: "Look around".into(),
            model: None,
        }
    }

    fn started_on(task_id: &str, model: &str) -> SubagentNews {
        SubagentNews::Started {
            id: task_id.into(),
            call: Some(format!("call-{task_id}")),
            description: "Look around".into(),
            model: Some(model.into()),
        }
    }

    fn ended(task_id: &str, status: SubagentStatus) -> SubagentNews {
        SubagentNews::Ended {
            id: task_id.into(),
            status,
            usage: None,
        }
    }

    fn call(id: &str, tool: &str, command: &str) -> Part {
        Part::Tool {
            id: id.into(),
            tool: Tool {
                name: tool.into(),
                input: json!({ "command": command }),
                command: (tool == "Bash").then(|| command.to_owned()),
            },
        }
    }

    #[test]
    fn only_agents_are_listed_and_each_once() {
        let now = Utc::now();
        let mut subagents = Subagents::default();

        assert_eq!(subagents.heard(started("a1"), None, now), Change::Status);
        assert_eq!(subagents.heard(started("a1"), None, now), Change::None);
        assert_eq!(
            subagents.heard(ended("b1", SubagentStatus::Finished), None, now),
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
        subagents.heard(started("a1"), None, now);

        for n in 0..STEPS + 2 {
            let call = call(&format!("t{n}"), "Bash", &format!("echo {n}"));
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
        let text = Part::Text("Nearly there.".into());
        subagents.said("call-a1", vec![text], None);
        assert_eq!(
            subagents.views(now)[0].last_message.as_deref(),
            Some("Nearly there.")
        );
        let report = Part::Text("All done.".into());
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
            subagents.heard(started(id), None, start);
        }
        let progress = SubagentNews::Progress {
            id: "a2".into(),
            usage: SubagentUsage {
                tokens: 17863,
                tool_uses: 1,
            },
        };
        assert_eq!(subagents.heard(progress, None, start), Change::Progress);

        let done = SubagentNews::Ended {
            id: "a1".into(),
            status: SubagentStatus::Finished,
            usage: Some(SubagentUsage {
                tokens: 21289,
                tool_uses: 2,
            }),
        };
        assert_eq!(subagents.heard(done, None, start), Change::Status);
        subagents.heard(ended("a2", SubagentStatus::Failed), None, start);
        subagents.heard(ended("a3", SubagentStatus::Stopped), None, start);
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
    fn an_outcome_tells_how_a_subagent_ended_and_what_it_last_said() {
        let now = Utc::now();
        let mut subagents = Subagents::default();
        subagents.heard(started("a1"), Some(ItemId(4)), now);
        subagents.heard(started("a2"), None, now);
        assert_eq!(subagents.outcome("a1"), None);
        assert_eq!(subagents.outcome("b1"), None);

        let long = "x".repeat(MESSAGE_LENGTH + 10);
        subagents.said("call-a1", vec![Part::Text("Looking.".into())], None);
        subagents.said("call-a1", vec![Part::Text(long.clone())], None);
        // The call of a2 returns while it runs; that of a1 only once it has ended.
        subagents.call_returned("call-a2");
        subagents.heard(ended("a1", SubagentStatus::Finished), None, now);
        subagents.call_returned("call-a1");
        subagents.heard(ended("a2", SubagentStatus::Failed), None, now);

        let first = subagents.outcome("a1").unwrap();
        assert_eq!(first.description, "Look around");
        assert_eq!(first.item, Some(ItemId(4)));
        assert_eq!(first.end, SubagentEnd::Finished);
        assert_eq!(first.report, long);
        assert!(!first.background);
        let shown = subagents.views(now)[0].last_message.clone().unwrap();
        assert_eq!(shown.chars().count(), MESSAGE_LENGTH + 1);
        let second = subagents.outcome("a2").unwrap();
        assert_eq!((second.report.as_str(), second.background), ("", true));

        // A second end of the same subagent is not one.
        assert_eq!(
            subagents.heard(ended("a1", SubagentStatus::Stopped), None, now),
            Change::None
        );
        assert_eq!(subagents.outcome("a1").unwrap().end, SubagentEnd::Finished);
    }

    #[test]
    fn the_model_asked_for_is_shown_until_the_subagent_names_its_own() {
        let now = Utc::now();
        let mut subagents = Subagents::default();
        subagents.heard(started_on("a1", "haiku"), None, now);
        subagents.heard(started("a2"), None, now);
        subagents.heard(started_on("a3", "haiku"), None, now);
        let models = |subagents: &Subagents| -> Vec<Option<String>> {
            let views = subagents.views(now).into_iter();
            views.map(|view| view.model).collect()
        };
        assert_eq!(
            models(&subagents),
            [Some("haiku".into()), None, Some("haiku".into())]
        );

        let full = || "claude-haiku-4-5".to_owned();
        assert_eq!(subagents.runs_on("call-a1", full()), Change::Progress);
        assert_eq!(subagents.runs_on("call-a1", full()), Change::None);
        assert_eq!(
            subagents.runs_on("call-a2", "claude-test-1".into()),
            Change::Progress
        );
        assert_eq!(subagents.runs_on("call-b1", full()), Change::None);
        assert_eq!(
            models(&subagents),
            [
                Some(full()),
                Some("claude-test-1".into()),
                Some("haiku".into())
            ]
        );

        // One that ended before it wrote anything keeps what was asked for.
        for id in ["a1", "a3"] {
            subagents.heard(ended(id, SubagentStatus::Stopped), None, now);
        }
        assert_eq!(subagents.outcome("a1").unwrap().model, Some(full()));
        assert_eq!(
            subagents.outcome("a3").unwrap().model.as_deref(),
            Some("haiku")
        );
    }

    #[test]
    fn a_description_names_its_item_at_the_start() {
        let described = |description: &str| {
            described_item(&SubagentNews::Started {
                id: "a1".into(),
                call: None,
                description: description.into(),
                model: None,
            })
        };

        assert_eq!(described("#12 Add the export endpoint"), Some(12));
        assert_eq!(described(" #12: Add the export endpoint"), Some(12));
        assert_eq!(described("#12"), Some(12));
        assert_eq!(described("Add the export endpoint (#12)"), None);
        assert_eq!(described("12 Add the export endpoint"), None);
        assert_eq!(described("#12th attempt"), None);
        assert_eq!(described("# 12 Add the export endpoint"), None);
        assert_eq!(described("#99999999999999999999 Too long for an id"), None);
        assert_eq!(described_item(&ended("a1", SubagentStatus::Finished)), None);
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

        let parts = [
            call("t1", "Read", "spool start 1"),
            call("t1", "Bash", "ls"),
            call("t1", "Bash", "spool start 2"),
            Part::Text("spool start 4".into()),
            call("t1", "Bash", "spool done 3"),
        ];
        assert_eq!(items_ran(&parts), [2, 3]);
    }

    #[test]
    fn what_a_subagent_ran_outranks_its_description() {
        let now = Utc::now();
        let mut subagents = Subagents::default();
        let item = |subagents: &Subagents, n: usize| subagents.views(now)[n].item_id;
        let ran = |subagents: &mut Subagents, task: &str, id: i64| {
            subagents.said(&format!("call-{task}"), vec![], Some(ItemId(id)))
        };
        subagents.heard(started("a1"), Some(ItemId(1)), now);
        subagents.heard(started("a2"), Some(ItemId(1)), now);
        subagents.heard(started("a3"), None, now);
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
        subagents.heard(ended("a1", SubagentStatus::Finished), None, now);
        subagents.heard(ended("a2", SubagentStatus::Failed), None, now);
        assert_eq!(subagents.running_items(), [ItemId(2)]);
        assert_eq!(item(&subagents, 0), Some(1));
        assert_eq!(item(&subagents, 1), Some(2));
    }
}
