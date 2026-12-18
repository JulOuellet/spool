# spool-api

The request and response types of spoold's HTTP API, as plain structs and
enums with serde. [`spoold`](../spoold/README.md) and
[`spool-cli`](../spool-cli/README.md) both depend on it, so they agree on the
JSON.

It must not contain logic (its `build.rs` only reads the current commit from git), and it knows nothing of `spool-core`: spoold
converts between core types and these.

| Module | Holds |
| --- | --- |
| `items` | `ItemView`, `CreateItem`, `EditItem`, `SetStatus`, `AddDependency` |
| `requests` | `RequestView`, `CreateRequest`, `HandleRequest`, `MoveRequest`, `Raiser` |
| `tasks` | `TaskView`, `CreateTask`, `EditTask`, `SetStatus`, `SetDueDate`, `SetDir`, `ListTasks` |
| `chat` | `ChatView` and its parts (messages, tool calls, approvals, subagents, context), `SendMessage`, `AnswerApproval`, commands and models, `SetModel`, `SetEffort`, `ManagerStatus`, and the `ChatChanged` and `ChatDelta` event payloads |
| `standalone` | `StandaloneView`, `CreateStandalone`, `RenameStandalone`, `SetClosed` |
| `terminal` | `OpenTerminal` (query of the WebSocket route) and `ClientMessage` (what a client sends over it) |
| `settings` | `Settings` |
| `usage` | `UsageView`, `LimitView` |
| `lib.rs` | `Health` and `CliState`; `BUILD`, the commit the workspace was built from, and `BUILD_HEADER`, the header the CLI sends it in |

The desktop app is written in TypeScript and cannot use this crate; it mirrors
the types by hand in `apps/desktop/src/lib/api.ts`. A change here needs the
same change there.

```
cargo test -p spool-api
```
