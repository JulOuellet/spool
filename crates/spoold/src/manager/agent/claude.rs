//! Claude Code as a manager's agent. It runs in its streaming JSON mode: one JSON document
//! per line in each direction. A `Ask` becomes a line on its stdin, and the lines on
//! its stdout become `Event`s.
//!
//! What spoold asks of Claude Code besides a turn is a `control_request` line, answered by
//! a `control_response` line carrying the same `request_id`.
//!
//! Claude Code 2.1 announces a subagent with `system` lines (`task_started`,
//! `task_progress`, `task_notification`) and passes on the subagent's own `assistant` and
//! `user` lines, marked with the id of the `Agent` tool call that started it.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::process::Stdio;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use chrono::Utc;
use serde_json::{Value, json};
use spool_api::chat::SubagentStatus;
use spool_core::chat::{ContextUsage, NewImage};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command as Process};
use tracing::warn;
use uuid::Uuid;

use super::{
    Approval, Ask, Event, Launch, Model, Offer, Part, SlashCommand, SubagentNews, SubagentUsage,
    Tool, ToolResult,
};
use crate::manager::Reply;

mod protocol;
mod usage;

use protocol::{
    Answer, Block, ContextAnswer, ControlRequest, Delta, Notice, Output, StreamEvent, TaskUsage,
};

// `spool` runs without asking, except for deleting a task and changing a setting or a
// task's folder, which clears chats.
const SETTINGS: &str = r#"{"permissions":{"allow":["Bash(spool:*)"],"ask":["Bash(spool task delete:*)","Bash(spool settings task-dir:*)","Bash(spool task dir:*)"]}}"#;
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
// Claude Code also announces the shell commands it runs in the background this way.
const AGENT_TASK: &str = "local_agent";
// The tool the manager starts a subagent with; its input may name a `model`.
const AGENT_TOOL: &str = "Agent";
// The tool a subagent hands its report to the manager with, as its `message`.
const REPORT_TOOL: &str = "SubagentHandback";
const SHELL_TOOL: &str = "Bash";

pub(in crate::manager) struct Claude {
    // Held so that the process is killed when this is dropped.
    _child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    exchange: Exchange,
}

impl Claude {
    /// The file in the folder Claude Code runs in that holds the user's notes for it.
    pub(in crate::manager) const NOTES_FILE: &str = "CLAUDE.md";

    /// Starts Claude Code, or says why it could not.
    pub(in crate::manager) fn start(launch: Launch<'_>) -> Result<Self, String> {
        let mut command = Process::new(launch.program);
        command
            .args(["--print", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            // Permission questions arrive on stdout and are answered on stdin.
            .args(["--permission-prompt-tool", "stdio"])
            // Auto mode: Claude Code runs what it judges safe and asks about the rest.
            .args(["--permission-mode", "auto"])
            .args(["--settings", SETTINGS])
            .args(["--append-system-prompt", launch.prompt])
            .args([
                if launch.resume {
                    "--resume"
                } else {
                    "--session-id"
                },
                launch.session,
            ])
            .current_dir(launch.dir)
            .envs(launch.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn().map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => format!(
                "Claude Code is not installed: could not run `{}`.",
                launch.program.to_string_lossy()
            ),
            _ => format!("Could not start Claude Code: {err}"),
        })?;
        let input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        Ok(Self {
            _child: child,
            input,
            output: BufReader::new(output).lines(),
            exchange: Exchange::default(),
        })
    }

    pub(in crate::manager) async fn send(&mut self, ask: Ask) -> io::Result<()> {
        let lines = self.exchange.lines_for(ask);
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        self.input.write_all(text.as_bytes()).await?;
        self.input.flush().await
    }

    /// The next thing Claude Code says, or nothing once it has exited or closed its
    /// output. Dropping this while it waits loses nothing: a line is read whole or not
    /// at all, and what a line held is kept until it is asked for.
    pub(in crate::manager) async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.exchange.events.pop_front() {
                return Some(event);
            }
            match self.output.next_line().await {
                Ok(Some(line)) => self.exchange.read(&line),
                Ok(None) | Err(_) => return None,
            }
        }
    }

    /// Whether a `Ask::Context` is still to be answered.
    pub(in crate::manager) fn context_asked(&self) -> bool {
        let mut pending = self.exchange.pending.values();
        pending.any(|pending| matches!(pending, Pending::Context))
    }
}

/// What is said to and heard from one Claude Code process, apart from the pipes it
/// travels through.
#[derive(Default)]
struct Exchange {
    /// The requests Claude Code has yet to answer, by request id.
    pending: HashMap<String, Pending>,
    /// Whether a model has answered this Claude Code process. Until then Claude Code
    /// names the model's whole window as the context's limit, not the one it keeps the
    /// conversation within (seen with 2.1.337: 1 000 000 tokens, then 400 000).
    replied: bool,
    /// The models the manager's calls of the `Agent` tool in this turn asked for, by
    /// the call's id, until the subagent each started is announced.
    asked_models: HashMap<String, String>,
    /// What the lines read so far said and nobody has asked for yet.
    events: VecDeque<Event>,
}

/// A request Claude Code has yet to answer.
enum Pending {
    Offer,
    /// The settings in force, which name the model the next reply will come from and the
    /// reasoning level it will be written at.
    Settings,
    /// How full the conversation's context is.
    Context,
    Model {
        model: String,
        reply: Option<Reply>,
    },
    /// A change of the reasoning level, whose answer says nothing of what came of it.
    /// That is told by the settings asked for right after, in the request `settings`.
    Effort {
        settings: String,
    },
    /// The settings in force after a change of the reasoning level.
    EffortSettings {
        effort: Option<String>,
        /// Why Claude Code refused the change, if it did.
        refused: Option<String>,
        reply: Option<Reply>,
    },
    /// How much of the plan is used.
    Usage {
        reply: Option<Reply>,
    },
}

impl Exchange {
    /// The lines that put `ask` to Claude Code: one, as a rule.
    fn lines_for(&mut self, ask: Ask) -> Vec<Value> {
        let line = match ask {
            Ask::Turn { text, images } => json!({
                "type": "user",
                "message": { "role": "user", "content": content(text, &images) },
            }),
            Ask::Answer { approval, allow } => {
                let decision = if allow {
                    json!({ "behavior": "allow", "updatedInput": approval.tool.input })
                } else {
                    json!({ "behavior": "deny", "message": "The user said no." })
                };
                json!({
                    "type": "control_response",
                    "response": {
                        "subtype": "success",
                        "request_id": approval.id,
                        "response": decision,
                    },
                })
            }
            // Claude Code answers with a result line, as at the end of any turn, and
            // stays ready for the next message.
            Ask::Interrupt => json!({
                "type": "control_request",
                "request_id": Uuid::new_v4().to_string(),
                "request": { "subtype": "interrupt" },
            }),
            Ask::Offer => self.request(json!({ "subtype": "initialize" }), Pending::Offer),
            Ask::Model => self.request(json!({ "subtype": "get_settings" }), Pending::Settings),
            Ask::SetModel { model, reply } => {
                let request = json!({ "subtype": "set_model", "model": model });
                self.request(request, Pending::Model { model, reply })
            }
            // Claude Code 2.1 answers this with a bare success, also for a level it does
            // not know or that the model lacks. Requests are answered in order, so the
            // settings asked for next are those the change left.
            Ask::SetEffort { effort, reply } => {
                let change = json!({
                    "subtype": "apply_flag_settings",
                    "settings": { "effortLevel": effort },
                });
                let settings_id = Uuid::new_v4().to_string();
                let change = self.request(
                    change,
                    Pending::Effort {
                        settings: settings_id.clone(),
                    },
                );
                let pending = Pending::EffortSettings {
                    effort,
                    refused: None,
                    reply,
                };
                self.pending.insert(settings_id.clone(), pending);
                let settings = json!({
                    "type": "control_request",
                    "request_id": settings_id,
                    "request": { "subtype": "get_settings" },
                });
                return vec![change, settings];
            }
            // Claude Code answers at once, also during a turn, from what the model last
            // reported: no model is reached.
            Ask::Context => {
                if !self.replied {
                    return Vec::new();
                }
                let request = json!({ "subtype": "get_context_usage", "detail": "summary" });
                self.request(request, Pending::Context)
            }
            Ask::Limits { reply } => self.request(usage::request(), Pending::Usage { reply }),
        };
        vec![line]
    }

    /// The line that asks Claude Code for something it answers with a `control_response`
    /// line.
    fn request(&mut self, request: Value, pending: Pending) -> Value {
        let request_id = Uuid::new_v4().to_string();
        self.pending.insert(request_id.clone(), pending);
        json!({
            "type": "control_request",
            "request_id": request_id,
            "request": request,
        })
    }

    /// Takes in one line of Claude Code's output.
    fn read(&mut self, line: &str) {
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
            } => self.events.push_back(Event::Delta(text)),
            Output::System {
                model,
                commands,
                terminal_slash_commands,
                notice,
            } => {
                let started = matches!(notice, Some(Notice::Init)).then_some(Event::TurnStarted);
                let news = notice
                    .and_then(|notice| subagent_news(notice, &mut self.asked_models))
                    .map(Event::Subagent);
                let terminal_only = terminal_slash_commands.map(Event::TerminalOnly);
                let commands = commands.map(|commands| Event::Commands(offered(commands)));
                let model = model.map(Event::Model);
                let events = [started, news, terminal_only, commands, model];
                self.events.extend(events.into_iter().flatten());
            }
            Output::ControlResponse { response } => self.answered(response),
            Output::RateLimitEvent { rate_limit_info } => {
                let limits = usage::limits_in(rate_limit_info, Utc::now());
                self.events.push_back(Event::LimitsMoved(limits));
            }
            Output::Assistant {
                message,
                parent_tool_use_id: Some(call),
            } => {
                let model = own_model(message.model);
                let parts = subagent_parts(message.content);
                self.events
                    .push_back(Event::SubagentSaid { call, model, parts });
            }
            Output::User {
                message,
                parent_tool_use_id: Some(call),
            } => {
                let results = tool_results(&message.content);
                self.events
                    .push_back(Event::SubagentReturned { call, results });
            }
            Output::Assistant {
                message,
                parent_tool_use_id: None,
            } => {
                let model = own_model(message.model);
                if model.is_some() {
                    self.replied = true;
                }
                for block in &message.content {
                    if let Block::ToolUse { id, name, input } = block
                        && name == AGENT_TOOL
                        && let Some(model) = input["model"].as_str()
                    {
                        self.asked_models.insert(id.clone(), model.to_owned());
                    }
                }
                let parts = parts(message.content);
                self.events.push_back(Event::Said { model, parts });
            }
            Output::User {
                message,
                parent_tool_use_id: None,
            } => {
                let results = tool_results(&message.content);
                if !results.is_empty() {
                    self.events.push_back(Event::Returned(results));
                }
            }
            Output::ControlRequest {
                request_id,
                request: ControlRequest::CanUseTool { tool_name, input },
            } => self.events.push_back(Event::Approval(Approval {
                id: request_id,
                tool: tool(tool_name, input),
            })),
            Output::Result { is_error, result } => {
                self.asked_models.clear();
                self.events.push_back(Event::TurnEnded {
                    failed: is_error,
                    text: result,
                });
            }
            _ => {}
        }
    }

    /// Takes in Claude Code's answer to one of spoold's requests.
    fn answered(&mut self, answer: Answer) {
        let refused = answer.error;
        let event = match self.pending.remove(&answer.request_id) {
            // A Claude Code that cannot say leaves the model to the first turn, and the
            // chat without a level.
            Some(Pending::Settings) => {
                let applied = &answer.response["applied"];
                let model = applied["model"].as_str();
                self.events
                    .extend(model.map(|model| Event::Model(model.to_owned())));
                applied
                    .get("effort")
                    .map(|_| Event::Effort(effort(applied)))
            }
            Some(Pending::Effort { settings }) => {
                if let Some(Pending::EffortSettings { refused: slot, .. }) =
                    self.pending.get_mut(&settings)
                {
                    *slot = refused;
                }
                None
            }
            Some(Pending::EffortSettings {
                effort: asked,
                refused: change_refused,
                reply,
            }) => Some(Event::EffortSet {
                effort: asked,
                outcome: match change_refused.or(refused) {
                    Some(error) => Err(error),
                    None => Ok(effort(&answer.response["applied"])),
                },
                reply,
            }),
            // A Claude Code that cannot count leaves the chat without a figure.
            Some(Pending::Context) => serde_json::from_value::<ContextAnswer>(answer.response)
                .ok()
                .filter(|counted| counted.max_tokens > 0)
                .map(|counted| {
                    Event::Context(ContextUsage {
                        tokens: counted.total_tokens,
                        window: counted.max_tokens,
                    })
                }),
            Some(Pending::Offer) => Some(Event::Offer(match refused {
                Some(error) => Err(error),
                None => serde_json::from_value::<protocol::Offer>(answer.response)
                    .map(offer)
                    .map_err(|err| format!("Could not read what Claude Code offers: {err}")),
            })),
            Some(Pending::Model { model, reply }) => Some(Event::ModelSet {
                model,
                outcome: match refused {
                    Some(error) => Err(error),
                    // Claude Code answers with the full name of the model.
                    None => Ok(answer.response["model"].as_str().map(str::to_owned)),
                },
                reply,
            }),
            // A Claude Code that cannot say leaves the board without figures.
            Some(Pending::Usage { reply }) => Some(Event::Limits {
                outcome: match refused {
                    Some(error) => Err(error),
                    None => Ok(usage::limits_in_answer(answer.response, Utc::now())),
                },
                reply,
            }),
            // The answer to an interrupt, which the result line already tells.
            None => None,
        };
        self.events.extend(event);
    }
}

/// The reasoning level in the `applied` part of Claude Code's settings: null for a model
/// that has no levels.
fn effort(applied: &Value) -> Option<String> {
    applied["effort"].as_str().map(str::to_owned)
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

/// The model of an `assistant` line, unless Claude Code wrote the message itself, which
/// it says with a name such as `<synthetic>`.
fn own_model(model: Option<String>) -> Option<String> {
    model.filter(|model| !model.starts_with('<'))
}

fn tool(name: String, input: Value) -> Tool {
    let command = input.get("command").and_then(Value::as_str);
    Tool {
        command: command.filter(|_| name == SHELL_TOOL).map(str::to_owned),
        name,
        input,
    }
}

fn parts(blocks: Vec<Block>) -> Vec<Part> {
    let part = |block| match block {
        Block::Text { text } => Some(Part::Text(text)),
        Block::ToolUse { id, name, input } => Some(Part::Tool {
            id,
            tool: tool(name, input),
        }),
        Block::Other => None,
    };
    blocks.into_iter().filter_map(part).collect()
}

/// As `parts`, for what a subagent wrote: its report to the manager is text too.
fn subagent_parts(blocks: Vec<Block>) -> Vec<Part> {
    let part = |block| match block {
        Block::Text { text } if !text.trim().is_empty() => Some(Part::Text(text)),
        Block::ToolUse { name, input, .. } if name == REPORT_TOOL => {
            Some(Part::Text(input["message"].as_str()?.to_owned()))
        }
        Block::ToolUse { id, name, input } => Some(Part::Tool {
            id,
            tool: tool(name, input),
        }),
        _ => None,
    };
    blocks.into_iter().filter_map(part).collect()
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
                output,
                failed: block["is_error"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// What a `system` line tells of a subagent, if it is about a task that is one. `asked`
/// has the models the manager's calls asked for, by call.
fn subagent_news(notice: Notice, asked: &mut HashMap<String, String>) -> Option<SubagentNews> {
    let usage = |usage: TaskUsage| SubagentUsage {
        tokens: usage.total_tokens,
        tool_uses: usage.tool_uses,
    };
    match notice {
        Notice::TaskStarted {
            task_id,
            task_type,
            tool_use_id,
            description,
        } => (task_type.as_deref() == Some(AGENT_TASK)).then(|| SubagentNews::Started {
            id: task_id,
            model: tool_use_id.as_ref().and_then(|call| asked.remove(call)),
            call: tool_use_id,
            description,
        }),
        Notice::TaskProgress {
            task_id,
            usage: used,
        } => Some(SubagentNews::Progress {
            id: task_id,
            usage: usage(used),
        }),
        Notice::TaskNotification {
            task_id,
            status,
            usage: used,
        } => Some(SubagentNews::Ended {
            id: task_id,
            status: match status.as_str() {
                "completed" => SubagentStatus::Finished,
                "failed" => SubagentStatus::Failed,
                _ => SubagentStatus::Stopped,
            },
            usage: used.map(usage),
        }),
        Notice::Init | Notice::Other => None,
    }
}

fn offer(offer: protocol::Offer) -> Offer {
    let model = |model: protocol::Model| Model {
        name: model.display_name.unwrap_or_else(|| model.value.clone()),
        description: model.description.unwrap_or_default(),
        resolved: model.resolved_model,
        efforts: model.supported_effort_levels,
        value: model.value,
    };
    Offer {
        commands: offered(offer.commands),
        models: offer.models.into_iter().map(model).collect(),
    }
}

/// Those of Claude Code's `commands` that the chat may offer.
fn offered(commands: Vec<protocol::SlashCommand>) -> Vec<SlashCommand> {
    // Two underscores mark the commands Claude Code keeps for its own use.
    let hidden = |name: &str| name.starts_with("__") || HIDDEN_COMMANDS.contains(&name);
    commands
        .into_iter()
        .filter(|command| !hidden(&command.name))
        .map(|command| SlashCommand {
            name: command.name,
            // The long descriptions come with a shorter one.
            description: command.menu_description.unwrap_or(command.description),
            argument_hint: command.argument_hint,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use tokio::sync::oneshot;

    use super::*;

    /// The line for an `ask` that takes one.
    fn only_line(exchange: &mut Exchange, ask: Ask) -> Value {
        let mut lines = exchange.lines_for(ask);
        assert_eq!(lines.len(), 1);
        lines.remove(0)
    }

    /// The line for `ask`, and the id its answer is to carry.
    fn asked(exchange: &mut Exchange, ask: Ask) -> (Value, String) {
        let line = only_line(exchange, ask);
        let id = line["request_id"].as_str().unwrap().to_owned();
        (line, id)
    }

    fn answer(id: &str, response: Value) -> String {
        json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": id, "response": response },
        })
        .to_string()
    }

    /// The events of one line.
    fn heard(exchange: &mut Exchange, line: impl ToString) -> Vec<Event> {
        exchange.read(&line.to_string());
        exchange.events.drain(..).collect()
    }

    fn png() -> NewImage {
        NewImage::new(b"\x89PNG\r\n\x1a\n".to_vec()).unwrap()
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

    #[test]
    fn requests_are_lines_of_claude_codes_protocol() {
        let mut exchange = Exchange::default();

        let turn = Ask::Turn {
            text: "hello".into(),
            images: Vec::new(),
        };
        assert_eq!(
            only_line(&mut exchange, turn),
            json!({ "type": "user", "message": { "role": "user", "content": "hello" } })
        );

        let (line, id) = asked(&mut exchange, Ask::Offer);
        assert_eq!(line["type"], "control_request");
        assert_eq!(line["request"], json!({ "subtype": "initialize" }));
        assert!(matches!(exchange.pending[&id], Pending::Offer));

        let (line, _) = asked(&mut exchange, Ask::Interrupt);
        assert_eq!(line["request"], json!({ "subtype": "interrupt" }));
        // Its answer is not waited for: the turn's end tells.
        assert_eq!(exchange.pending.len(), 1);

        let approval = |input: Value| Approval {
            id: "r1".into(),
            tool: tool("Bash".into(), input),
        };
        let allow = Ask::Answer {
            approval: approval(json!({ "command": "ls" })),
            allow: true,
        };
        let line = only_line(&mut exchange, allow);
        assert_eq!(line["type"], "control_response");
        assert_eq!(line["response"]["request_id"], "r1");
        assert_eq!(
            line["response"]["response"],
            json!({ "behavior": "allow", "updatedInput": { "command": "ls" } })
        );
        let deny = Ask::Answer {
            approval: approval(json!({})),
            allow: false,
        };
        let line = only_line(&mut exchange, deny);
        assert_eq!(line["response"]["response"]["behavior"], "deny");
    }

    #[test]
    fn an_answer_goes_to_the_request_it_names() {
        let mut exchange = Exchange::default();
        let (_, offer) = asked(&mut exchange, Ask::Offer);
        let (reply, mut waiting) = oneshot::channel();
        let set = Ask::SetModel {
            model: "quick".into(),
            reply: Some(reply),
        };
        let (line, model) = asked(&mut exchange, set);
        assert_eq!(
            line["request"],
            json!({ "subtype": "set_model", "model": "quick" })
        );
        let (_, settings) = asked(&mut exchange, Ask::Model);

        let events = heard(
            &mut exchange,
            answer(
                &settings,
                json!({ "applied": { "model": "claude-quick-test" } }),
            ),
        );
        // A Claude Code that names no level says nothing of it.
        assert!(matches!(&events[..], [Event::Model(model)] if model == "claude-quick-test"));
        let (_, settings) = asked(&mut exchange, Ask::Model);
        let applied = json!({ "model": "claude-quick-test", "effort": "medium" });
        let events = heard(
            &mut exchange,
            answer(&settings, json!({ "applied": applied })),
        );
        assert!(matches!(
            &events[..],
            [Event::Model(_), Event::Effort(Some(effort))] if effort == "medium"
        ));

        let events = heard(
            &mut exchange,
            answer(&model, json!({ "model": "claude-q" })),
        );
        let mut events = events.into_iter();
        let (
            Some(Event::ModelSet {
                model,
                outcome,
                reply,
            }),
            None,
        ) = (events.next(), events.next())
        else {
            panic!("not the answer to a change of model");
        };
        assert_eq!(model, "quick");
        assert_eq!(outcome, Ok(Some("claude-q".into())));
        // The slot comes back as it went, for the worker to answer.
        reply.unwrap().send(Ok(())).unwrap();
        assert_eq!(waiting.try_recv(), Ok(Ok(())));

        let commands = json!([
            { "name": "deploy", "description": "Ship it", "argumentHint": "[target]" },
            { "name": "review", "description": "A long text.", "menuDescription": "Review" },
            { "name": "clear", "description": "Start a new session" },
            { "name": "__internal", "description": "Not for people" },
        ]);
        let models = json!([
            { "value": "default", "resolvedModel": "claude-test-1", "displayName": "Default",
              "supportsEffort": true, "supportedEffortLevels": ["low", "high"] },
            { "value": "quick" },
        ]);
        let events = heard(
            &mut exchange,
            answer(&offer, json!({ "commands": commands, "models": models })),
        );
        let [Event::Offer(Ok(offer))] = &events[..] else {
            panic!("not an offer: {events:?}");
        };
        let commands: Vec<_> = offer.commands.iter().map(shown).collect();
        assert_eq!(
            commands,
            [("deploy", "Ship it", "[target]"), ("review", "Review", "")]
        );
        let models = offer.models.iter();
        let models: Vec<_> = models
            .map(|model| (model.value.as_str(), model.name.as_str(), &model.resolved))
            .collect();
        assert_eq!(
            models,
            [
                ("default", "Default", &Some("claude-test-1".into())),
                ("quick", "quick", &None),
            ]
        );
        assert_eq!(offer.models[0].efforts, ["low", "high"]);
        assert!(offer.models[1].efforts.is_empty());

        // Answered once: the same line again says nothing, like any unknown answer.
        assert!(heard(&mut exchange, answer(&settings, json!({}))).is_empty());
        assert!(exchange.pending.is_empty());
    }

    fn shown(command: &SlashCommand) -> (&str, &str, &str) {
        let SlashCommand {
            name,
            description,
            argument_hint,
        } = command;
        (name, description, argument_hint)
    }

    #[test]
    fn a_refusal_is_passed_on_to_whoever_asked() {
        let mut exchange = Exchange::default();
        let set = Ask::SetModel {
            model: "nonsense".into(),
            reply: None,
        };
        let (_, id) = asked(&mut exchange, set);
        let refusal = json!({
            "type": "control_response",
            "response": { "subtype": "error", "request_id": id, "error": "Model not found" },
        });

        let events = heard(&mut exchange, refusal);

        assert!(matches!(
            &events[..],
            [Event::ModelSet { outcome: Err(error), reply: None, .. }] if error == "Model not found"
        ));
    }

    /// The two lines that ask for a reasoning level, and the ids of their answers.
    fn effort_asked(exchange: &mut Exchange, effort: Option<&str>) -> (Value, String, String) {
        let set = Ask::SetEffort {
            effort: effort.map(str::to_owned),
            reply: None,
        };
        let lines = exchange.lines_for(set);
        let [change, settings] = &lines[..] else {
            panic!("not a change and a question: {lines:?}");
        };
        assert_eq!(settings["request"], json!({ "subtype": "get_settings" }));
        let id = |line: &Value| line["request_id"].as_str().unwrap().to_owned();
        (change["request"].clone(), id(change), id(settings))
    }

    #[test]
    fn a_change_of_level_is_followed_by_the_settings_it_left() {
        let mut exchange = Exchange::default();
        let applied = |effort: Value| json!({ "applied": { "model": "m", "effort": effort } });

        let (change, changed, settings) = effort_asked(&mut exchange, Some("high"));
        assert_eq!(
            change,
            json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": "high" } })
        );
        // Claude Code agrees without a word of what it made of the level.
        assert!(heard(&mut exchange, answer(&changed, Value::Null)).is_empty());
        let events = heard(&mut exchange, answer(&settings, applied(json!("high"))));
        assert!(matches!(
            &events[..],
            [Event::EffortSet { effort: Some(asked), outcome: Ok(Some(now)), reply: None }]
                if asked == "high" && now == "high"
        ));

        // A level it did not take leaves another one in force, or none.
        let (_, changed, settings) = effort_asked(&mut exchange, Some("nonsense"));
        heard(&mut exchange, answer(&changed, Value::Null));
        let events = heard(&mut exchange, answer(&settings, applied(json!("high"))));
        assert!(matches!(
            &events[..],
            [Event::EffortSet { effort: Some(asked), outcome: Ok(Some(now)), .. }]
                if asked == "nonsense" && now == "high"
        ));

        // No level stands for Claude Code's own choice; a model without levels has none.
        let (change, changed, settings) = effort_asked(&mut exchange, None);
        assert_eq!(change["settings"], json!({ "effortLevel": null }));
        heard(&mut exchange, answer(&changed, Value::Null));
        let events = heard(&mut exchange, answer(&settings, applied(Value::Null)));
        assert!(matches!(
            &events[..],
            [Event::EffortSet {
                effort: None,
                outcome: Ok(None),
                ..
            }]
        ));

        let (_, changed, settings) = effort_asked(&mut exchange, Some("low"));
        let refusal = json!({
            "type": "control_response",
            "response": { "subtype": "error", "request_id": changed, "error": "Not now" },
        });
        assert!(heard(&mut exchange, refusal).is_empty());
        let events = heard(&mut exchange, answer(&settings, applied(json!("high"))));
        assert!(matches!(
            &events[..],
            [Event::EffortSet { outcome: Err(error), .. }] if error == "Not now"
        ));
        assert!(exchange.pending.is_empty());
    }

    #[test]
    fn the_context_is_only_asked_for_once_a_model_has_answered() {
        let mut exchange = Exchange::default();
        assert!(exchange.lines_for(Ask::Context).is_empty());

        // What Claude Code writes itself does not count, nor what a subagent's model does.
        let own =
            json!({ "type": "assistant", "message": { "model": "<synthetic>", "content": [] } });
        let events = heard(&mut exchange, own);
        assert!(matches!(&events[..], [Event::Said { model: None, .. }]));
        let subagent = json!({
            "type": "assistant", "parent_tool_use_id": "t9",
            "message": { "model": "claude-subagent-1", "content": [] },
        });
        heard(&mut exchange, subagent);
        assert!(exchange.lines_for(Ask::Context).is_empty());

        let reply = json!({
            "type": "assistant", "parent_tool_use_id": null,
            "message": { "model": "claude-test-1", "content": [{ "type": "text", "text": "Hi." }] },
        });
        let events = heard(&mut exchange, reply);
        let [Event::Said { model, parts }] = &events[..] else {
            panic!("not a message: {events:?}");
        };
        assert_eq!(model.as_deref(), Some("claude-test-1"));
        assert!(matches!(&parts[..], [Part::Text(text)] if text == "Hi."));

        let (line, id) = asked(&mut exchange, Ask::Context);
        assert_eq!(
            line["request"],
            json!({ "subtype": "get_context_usage", "detail": "summary" })
        );
        let counted = answer(&id, json!({ "totalTokens": 1500, "maxTokens": 400000 }));
        let events = heard(&mut exchange, counted);
        let counted = ContextUsage {
            tokens: 1500,
            window: 400_000,
        };
        assert!(matches!(&events[..], [Event::Context(context)] if *context == counted));

        // A Claude Code that cannot count says nothing.
        let (_, id) = asked(&mut exchange, Ask::Context);
        assert!(heard(&mut exchange, answer(&id, json!({ "maxTokens": 0 }))).is_empty());
    }

    #[test]
    fn a_turns_lines_become_events() {
        let mut exchange = Exchange::default();

        let init = json!({
            "type": "system", "subtype": "init", "model": "claude-test-1",
            "terminal_slash_commands": ["vim"],
        });
        let events = heard(&mut exchange, init);
        assert!(matches!(
            &events[..],
            [Event::TurnStarted, Event::TerminalOnly(names), Event::Model(model)]
                if names == &["vim"] && model == "claude-test-1"
        ));
        // Only that line starts a turn.
        let changed = json!({ "type": "system", "subtype": "commands_changed", "commands": [] });
        let events = heard(&mut exchange, changed);
        assert!(matches!(&events[..], [Event::Commands(_)]));

        let delta = json!({
            "type": "stream_event",
            "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "On " } },
        });
        let events = heard(&mut exchange, delta);
        assert!(matches!(&events[..], [Event::Delta(text)] if text == "On "));

        assert!(heard(&mut exchange, "not json at all").is_empty());
        assert!(heard(&mut exchange, json!({ "type": "something_new" })).is_empty());

        let call = |tool: &str| {
            json!({
                "type": "assistant",
                "message": { "content": [
                    { "type": "thinking", "thinking": "" },
                    { "type": "tool_use", "id": "t0", "name": tool, "input": { "command": "spool queue" } },
                ] },
            })
        };
        let events = heard(&mut exchange, call("Bash"));
        let [Event::Said { model: None, parts }] = &events[..] else {
            panic!("not a message: {events:?}");
        };
        let [Part::Tool { id, tool }] = &parts[..] else {
            panic!("not a tool call: {parts:?}");
        };
        assert_eq!((id.as_str(), tool.name.as_str()), ("t0", "Bash"));
        assert_eq!(tool.command.as_deref(), Some("spool queue"));
        assert_eq!(tool.summary(), "spool queue");
        // Only a shell's `command` is a command line.
        let events = heard(&mut exchange, call("Read"));
        let [Event::Said { parts, .. }] = &events[..] else {
            panic!("not a message: {events:?}");
        };
        let [Part::Tool { tool, .. }] = &parts[..] else {
            panic!("not a tool call: {parts:?}");
        };
        assert_eq!(tool.command, None);
        assert_eq!(tool.summary(), r#"Read {"command":"spool queue"}"#);

        let returned = json!({
            "type": "user",
            "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t0", "content": "The queue is empty.", "is_error": false },
                { "type": "tool_result", "tool_use_id": "t1", "content": [{ "type": "text", "text": "a" }, { "type": "text", "text": "b" }], "is_error": true },
            ] },
        });
        let events = heard(&mut exchange, returned);
        let [Event::Returned(results)] = &events[..] else {
            panic!("not results: {events:?}");
        };
        let results: Vec<_> = results
            .iter()
            .map(|result| (result.id.as_str(), result.output.as_str(), result.failed))
            .collect();
        assert_eq!(
            results,
            [("t0", "The queue is empty.", false), ("t1", "a\nb", true)]
        );
        // What the user said, echoed, holds no result.
        let echo = json!({ "type": "user", "message": { "role": "user", "content": "hello" } });
        assert!(heard(&mut exchange, echo).is_empty());

        let question = json!({
            "type": "control_request", "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "spool task delete 3" } },
        });
        let events = heard(&mut exchange, question);
        let [Event::Approval(approval)] = &events[..] else {
            panic!("not a question: {events:?}");
        };
        assert_eq!(approval.id, "r1");
        assert_eq!(approval.tool.summary(), "spool task delete 3");

        let end = json!({ "type": "result", "subtype": "success", "is_error": false, "result": "On it." });
        let events = heard(&mut exchange, end);
        assert!(matches!(
            &events[..],
            [Event::TurnEnded { failed: false, text: Some(text) }] if text == "On it."
        ));
        let interrupted =
            json!({ "type": "result", "subtype": "error_during_execution", "is_error": true });
        let events = heard(&mut exchange, interrupted);
        assert!(matches!(
            &events[..],
            [Event::TurnEnded {
                failed: true,
                text: None
            }]
        ));
    }

    #[test]
    fn the_plans_limits_are_read_from_an_answer_and_from_a_turns_lines() {
        let mut exchange = Exchange::default();
        let (line, id) = asked(&mut exchange, Ask::Limits { reply: None });
        assert_eq!(line["request"]["subtype"], "get_usage");

        let window = json!({ "utilization": 13, "utilization_precise": 12.5, "resets_at": null });
        let figures =
            json!({ "rate_limits_available": true, "rate_limits": { "five_hour": window } });
        let events = heard(&mut exchange, answer(&id, figures));
        let [
            Event::Limits {
                outcome: Ok(Some(limits)),
                reply: None,
            },
        ] = &events[..]
        else {
            panic!("not the plan's limits: {events:?}");
        };
        assert_eq!(
            (limits[0].name.as_str(), limits[0].used),
            ("five_hour", Some(12.5))
        );

        // Claude Code could not read them this time.
        let (_, id) = asked(&mut exchange, Ask::Limits { reply: None });
        let nothing = json!({ "rate_limits_available": true, "rate_limits": null });
        let events = heard(&mut exchange, answer(&id, nothing));
        assert!(matches!(
            &events[..],
            [Event::Limits {
                outcome: Ok(None),
                ..
            }]
        ));

        let moved = json!({
            "type": "rate_limit_event",
            "rate_limit_info": { "status": "allowed", "unifiedWindows": {
                "seven_day": { "utilization": 0.41, "resetsAt": 4071315600_i64, "status": "allowed" },
            } },
        });
        let events = heard(&mut exchange, moved);
        let [Event::LimitsMoved(limits)] = &events[..] else {
            panic!("not limits that moved: {events:?}");
        };
        assert_eq!(
            (limits[0].name.as_str(), limits[0].used),
            ("seven_day", Some(41.0))
        );
    }

    fn task(subtype: &str, rest: Value) -> Value {
        let mut line = json!({ "type": "system", "subtype": subtype, "task_id": "a1" });
        line.as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        line
    }

    #[test]
    fn a_subagents_lines_become_news_of_it() {
        let mut exchange = Exchange::default();
        let started = |task_type: &str| {
            task(
                "task_started",
                json!({ "tool_use_id": "toolu_1", "description": "#12 Look around", "task_type": task_type }),
            )
        };

        // A shell command in the background is a task too, but no subagent.
        assert!(heard(&mut exchange, started("local_bash")).is_empty());
        let events = heard(&mut exchange, started(AGENT_TASK));
        assert!(matches!(
            &events[..],
            [Event::Subagent(SubagentNews::Started { id, call: Some(call), description, model: None })]
                if id == "a1" && call == "toolu_1" && description == "#12 Look around"
        ));

        let usage =
            json!({ "usage": { "total_tokens": 17863, "tool_uses": 1, "duration_ms": 1387 } });
        let events = heard(&mut exchange, task("task_progress", usage.clone()));
        assert!(matches!(
            &events[..],
            [Event::Subagent(SubagentNews::Progress {
                usage: SubagentUsage {
                    tokens: 17863,
                    tool_uses: 1
                },
                ..
            })]
        ));

        // Not one of the lines spoold relies on.
        let updated = task(
            "task_updated",
            json!({ "patch": { "status": "completed" } }),
        );
        assert!(heard(&mut exchange, updated).is_empty());

        for (status, usage, ended) in [
            ("completed", usage.clone(), SubagentStatus::Finished),
            ("failed", usage, SubagentStatus::Failed),
            ("stopped", json!({}), SubagentStatus::Stopped),
        ] {
            let mut line = task("task_notification", usage);
            line["status"] = status.into();
            let counted = line.get("usage").is_some();
            let events = heard(&mut exchange, line);
            let [Event::Subagent(SubagentNews::Ended { status, usage, .. })] = &events[..] else {
                panic!("not the end of a subagent: {events:?}");
            };
            assert_eq!((*status, usage.is_some()), (ended, counted));
        }
    }

    #[test]
    fn a_subagent_starts_with_the_model_its_call_asked_for() {
        let mut exchange = Exchange::default();
        let call = |id: &str, name: &str, input: Value| json!({ "type": "tool_use", "id": id, "name": name, "input": input });
        let called = json!({
            "type": "assistant", "parent_tool_use_id": null,
            "message": { "model": "claude-test-1", "content": [
                call("toolu_1", AGENT_TOOL, json!({ "description": "Rename", "model": "haiku", "prompt": "Do it." })),
                call("toolu_2", AGENT_TOOL, json!({ "description": "Think", "prompt": "Do it." })),
                call("toolu_3", "Other", json!({ "model": "opus" })),
            ] },
        });
        heard(&mut exchange, called);
        let mut started = |call: &str| {
            let line = task(
                "task_started",
                json!({ "tool_use_id": call, "description": "Rename", "task_type": AGENT_TASK }),
            );
            match heard(&mut exchange, line).pop() {
                Some(Event::Subagent(SubagentNews::Started { model, .. })) => model,
                other => panic!("not the start of a subagent: {other:?}"),
            }
        };

        assert_eq!(started("toolu_1").as_deref(), Some("haiku"));
        assert_eq!(started("toolu_2"), None);
        assert_eq!(started("toolu_3"), None);

        // What Claude Code writes in a subagent's name is of no model.
        let synthetic = json!({
            "type": "assistant", "parent_tool_use_id": "toolu_1",
            "message": { "model": "<synthetic>", "content": [] },
        });
        let events = heard(&mut exchange, synthetic);
        assert!(matches!(
            &events[..],
            [Event::SubagentSaid { model: None, .. }]
        ));
    }

    #[test]
    fn what_a_subagent_writes_is_kept_apart_from_the_managers_own() {
        let mut exchange = Exchange::default();
        let wrote = json!({
            "type": "assistant", "parent_tool_use_id": "toolu_1",
            "message": { "model": "claude-subagent-1", "content": [
                { "type": "thinking", "thinking": "" },
                { "type": "text", "text": "  " },
                { "type": "text", "text": "Nearly there." },
                { "type": "tool_use", "id": "s1", "name": "Bash", "input": { "command": "spool start 12" } },
                { "type": "tool_use", "id": "s2", "name": REPORT_TOOL, "input": { "message": "All done." } },
                { "type": "tool_use", "id": "s3", "name": REPORT_TOOL, "input": {} },
            ] },
        });

        let events = heard(&mut exchange, wrote);

        let [Event::SubagentSaid { call, model, parts }] = &events[..] else {
            panic!("not a subagent's message: {events:?}");
        };
        assert_eq!(call, "toolu_1");
        assert_eq!(model.as_deref(), Some("claude-subagent-1"));
        let [
            Part::Text(text),
            Part::Tool { id, tool },
            Part::Text(report),
        ] = &parts[..]
        else {
            panic!("not what the subagent wrote: {parts:?}");
        };
        assert_eq!(
            (text.as_str(), report.as_str()),
            ("Nearly there.", "All done.")
        );
        assert_eq!(
            (id.as_str(), tool.command.as_deref()),
            ("s1", Some("spool start 12"))
        );
        // A subagent's model says nothing of the manager's.
        assert!(exchange.lines_for(Ask::Context).is_empty());

        let got = json!({
            "type": "user", "parent_tool_use_id": "toolu_1",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "s1", "content": "ok", "is_error": false },
            ] },
        });
        let events = heard(&mut exchange, got);
        assert!(matches!(
            &events[..],
            [Event::SubagentReturned { call, results }]
                if call == "toolu_1" && results[0].id == "s1" && results[0].output == "ok"
        ));
    }
}
