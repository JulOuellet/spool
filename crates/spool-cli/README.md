# spool-cli

The `spool` command. It changes and shows the board by calling
[`spoold`](../spoold/README.md) over HTTP.

It is mainly for agents: the managers and their subagents record progress with
it. The desktop app offers the same changes by hand. The crate depends only on
[`spool-api`](../spool-api/README.md), never on `spool-core`.

## Running

```
cargo run -q -p spool-cli -- --help
cargo run -q -p spool-cli -- task add "Billing rework" --ref PAY-12
```

The binary is named `spool`. It calls spoold at `SPOOL_ADDR`, by default
`127.0.0.1:7878`, and fails with a message if spoold is not running. spoold
sets `SPOOL_ADDR` for its managers.

`--json` on any command prints spoold's JSON response instead of formatted
text. Every command has `--help`.

## Commands

Items are named by id; tasks by ref or id.

Items:

| Command | Does |
| --- | --- |
| `spool add <title> [--task <task>] [--queue]` | Add an item. Without a task it goes to the end of the queue; with one it is queued only with `--queue`. |
| `spool list` | Show every item |
| `spool start <id>`, `done`, `block`, `todo` | Set an item's status. A done item leaves the queue. |
| `spool edit <id> <title>` | Change an item's title |
| `spool remove <id>` | Remove an item for good |
| `spool depend <id> --on <id> [--remove]` | Make an item wait for another item of the same task, or undo that |

Queue:

| Command | Does |
| --- | --- |
| `spool queue` | Show the queue in order |
| `spool enqueue <id> [--note <why>] [--front \| --at <n>]` | Queue an item, or change the note of a queued one |
| `spool handled <id>` | Take an item out of the queue; its status stays |

There is no command to reorder the queue: that is done by the user in the app.

Tasks:

| Command | Does |
| --- | --- |
| `spool task add <title> [--ref] [--link] [--start] [--due] [--dir]` | Create a task |
| `spool task list [--all]` | List tasks; `--all` includes archived ones |
| `spool task edit <task> [--title] [--ref \| --no-ref] [--link \| --no-link] [--start] [--due \| --no-due]` | Change what is named; the rest stays |
| `spool task done <task>`, `reopen`, `archive` | Set a task's status |
| `spool task due <task> [<date> \| --clear]` | Set or clear the due date |
| `spool task dir <task> [<dir> \| --clear]` | Set or clear the folder the task's work happens in |
| `spool task delete <task>` | Delete a task and its items for good |

Managers and the rest:

| Command | Does |
| --- | --- |
| `spool tell <task> <message>` | As the root manager, tell a task's manager what to do. Its answer comes back later, in the root manager's conversation. Refused unless `SPOOL_MANAGER` is `root`. |
| `spool chat [<task>] [--last <n>]` | Show the end of a conversation with a manager, and what it is doing |
| `spool usage` | Show how much of the Claude plan is used and when each limit resets |
| `spool settings` | Show the settings |
| `spool settings task-dir [<dir> \| --clear]` | Set or clear the default folder for tasks without one |

Dates are `YYYY-MM-DD`.

## Tests

```
cargo test -p spool-cli
```
