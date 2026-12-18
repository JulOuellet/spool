# spoold

The daemon. It owns the database, serves the HTTP API that the CLI and the
desktop app use, and runs the managers (Claude Code processes) and the
terminals.

It holds the process lifecycle, the configuration, the axum routes and the
conversion between `spool-core` types and `spool-api` types. Domain rules and
SQL belong in [`spool-core`](../spool-core/README.md), not here.

## Running

```
cargo build
SPOOL_DB=/tmp/spool-dev.db SPOOL_ADDR=127.0.0.1:7999 target/debug/spoold
curl http://127.0.0.1:7999/health
```

Build the whole workspace rather than spoold alone: the managers are given the `spool`
next to spoold's executable, and it has to be of the same build. `/health` says whether
it is (`cli`), and spoold logs a warning at startup when it is not. Requests from a
`spool` of another build are answered `426` with a message saying to rebuild both.

It logs to stderr and stops cleanly on SIGINT or SIGTERM.

| Variable | Meaning | Default |
| --- | --- | --- |
| `SPOOL_DB` | Path of the database file | `$XDG_DATA_HOME/spool/spool.db`, else `~/.local/share/spool/spool.db` |
| `SPOOL_ADDR` | Address to listen on | `127.0.0.1:7878` |
| `SPOOL_MANAGER_DIR` | Folder of the root manager | `manager` next to the database |
| `SPOOL_CLAUDE` | Executable started for a manager | `claude` |
| `RUST_LOG` | Log filter | `info` |

There is no authentication: spoold is meant to listen on the loopback address
only.

## Modules

| Module | Holds |
| --- | --- |
| `main.rs` | Startup, configuration from the environment, shutdown |
| `http.rs` | The router, shared state, CORS, the layer that announces changes and the one that refuses a CLI of another build |
| `cli.rs` | Whether the `spool` on the managers' path is of this build |
| `routes/` | One file per area: `items`, `requests` (the queue), `tasks`, `chat`, `standalone` (the user's own chats), `scope` (which chat a request means), `terminal`, `settings`, `usage` |
| `events.rs` | The event stream |
| `manager.rs`, `manager/subagents.rs` | The managers and what is known of their subagents |
| `manager/agent.rs`, `manager/agent/claude*` | What a manager asks of its agent and hears from it, and Claude Code as that agent |
| `terminal.rs` | Shells in pseudo-terminals |
| `usage.rs` | The Claude plan's limits, as the managers' agent last gave them |
| `error.rs` | `ApiError`, and core errors mapped to HTTP status codes |
| `manager_prompt*.md`, `manager_notes.md` | The managers' instructions, and the first content of the root manager's `CLAUDE.md` |

## Routes

Bodies are JSON, with the types of [`spool-api`](../spool-api/README.md).
`{task}` and `?task=` take a task's ref or its id.

| Area | Route | Does |
| --- | --- | --- |
| Board | `GET`, `POST /tasks` | List tasks in the user's order (`?archived=true` includes archived ones); create one, which goes last |
| | `PATCH`, `DELETE /tasks/{task}` | Change title, ref, link or dates; delete a task and its items |
| | `PUT /tasks/{task}/status` | Open, done or archived |
| | `PUT /tasks/{task}/due-date` | Set or clear the due date |
| | `PUT /tasks/{task}/dir` | Set or clear the task's folder |
| | `PUT /tasks/{task}/position` | Move the task in the user's order |
| | `GET`, `POST /items` | List every item; create one |
| | `PATCH`, `DELETE /items/{id}` | Change the title; remove the item |
| | `PUT /items/{id}/status` | Set the status |
| | `POST /items/{id}/dependencies` | Add a dependency |
| | `DELETE /items/{id}/dependencies/{depends_on}` | Remove one |
| Queue | `GET`, `POST /queue` | The requests to the user, in order; raise one |
| | `POST /queue/{id}/handled` | Mark one handled, with an optional reply; the manager who raised it is told |
| | `DELETE /queue/{id}` | Withdraw one; nobody is told |
| | `PUT /queue/{id}/position` | Move one |
| Chat | `GET /chat` | The current conversation with a manager, and its state |
| | `GET /chat/status` | What each started manager is doing |
| | `POST /chat/messages` | Send the user's message, with optional images |
| | `GET /chat/images/{id}` | An attached image |
| | `POST /chat/instructions` | An instruction from the root manager to a task's manager |
| | `POST /chat/approval` | Answer a manager's question |
| | `POST /chat/stop` | Interrupt the reply in progress |
| | `POST /chat/conversations` | Start a new conversation |
| | `GET /chat/commands` | The slash commands and models (with their reasoning levels) of the manager's Claude Code |
| | `POST /chat/model` | Change the manager's model |
| | `POST /chat/effort` | Change the reasoning level the manager works at |
| Chats | `GET`, `POST /chats` | The standalone chats, closed ones included; create one in a folder, on a model |
| | `PATCH /chats/{id}` | Rename one |
| | `PUT /chats/{id}/closed` | Close one (its Claude Code and terminal stop) or reopen it |
| | `DELETE /chats/{id}` | Delete one and its conversations for good |
| Terminal | `GET /terminal` | WebSocket to a chat's shell (`?task=` or `?chat=`, `&cols=&rows=`) |
| Settings | `GET`, `PUT /settings` | Read or save the settings as one document |
| Usage | `GET /usage` | The Claude plan's limits |
| Events | `GET /events` | The event stream |
| | `GET /health` | Status, version, build, and whether the managers' `spool` is of that build |

The chat routes mean the root manager without `?task=`, that task's manager
with it, and a standalone chat with `?chat=<id>`; both together are refused.
`GET /chat/images/{id}` takes neither, and `POST /chat/instructions` only a task.

## Events

`GET /events` is a server-sent event stream. Clients refetch when told to;
requests in the other direction stay plain HTTP.

| Event | Meaning |
| --- | --- |
| `board_changed` | Something changed. Sent after every successful `POST`, `PUT`, `PATCH` or `DELETE`, by a layer in `http.rs`, so new routes need no extra code. Also sent to a client that fell behind. |
| `chat_changed` | A conversation changed. Carries `task_id` and `chat_id` (both `null` for the root manager). |
| `chat_delta` | The next piece of a manager's reply (`task_id`, `chat_id`, `text`). |
| `usage_changed` | The plan's limits changed. |

## Allowed origins

CORS allows two origins: `http://localhost:5173` (the Vite dev server) and
`spool://app` (the built desktop app). The terminal route checks the `Origin`
header against the same list itself, because CORS does not cover WebSockets.

## Managers

A manager is a `claude` process in streaming JSON mode, one JSON document per
line on stdin and stdout. spoold starts it when the manager is first sent a
message and resumes its conversation after a restart. The root manager runs in
the manager folder; a task's manager in the task's folder, else the default
task folder from the settings, else `manager/tasks/<id>`. A standalone chat
runs in its own folder, with a short prompt of its own instead of the manager
instructions, and its turns are reported to nobody. Each gets
`SPOOL_ADDR` and `SPOOL_MANAGER` in its environment so that `spool` reaches
this spoold.

Permissions are Claude Code's auto mode, plus rules that let `spool` commands
run unasked except a few destructive ones. A question from Claude Code becomes
an approval that the user answers in the app.

Conversations are stored in the database (`chat_sessions`, `chat_messages`,
`chat_images`). Subagents are kept in memory only.

[`AGENTS.md`](../../AGENTS.md) describes all of this in depth, including what
is relied on from Claude Code's output.

## Terminals

One shell (`$SHELL`) per chat, in a pseudo-terminal in that manager's folder.
It starts when first opened and keeps running unseen; the last 256 KiB of
output are replayed to whoever opens it again.

## Tests

```
cargo test -p spoold
```

The manager tests start `tests/fake-claude.sh` in place of `claude`, so they
reach no model.
