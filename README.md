# spool

spool is a personal workflow manager. It puts the work of several parallel
tasks on one interactive board, keeps a queue of what needs your attention,
and runs Claude Code sessions that you chat with in the app and that do the
work. The aim is less context switching.

## Terms

- **Task**: a piece of work that groups items, such as a Jira epic. It can
  have a short unique ref, a link, a start and a due date, and a folder its
  work happens in. It is open, done or archived.
- **Item**: one unit of work, part of a task. It is `todo`,
  `in_progress`, `blocked` or `done`, and may depend on other items of the
  same task.
- **Queue**: the ordered list of what is needed from you. Each entry is a
  request: something to do ("merge PR #12") or to decide, raised by a manager
  or by you, and optionally about a task or an item. When you mark a manager's
  request as handled, with a reply if it was a question, that manager is told
  and carries on.
- **Manager**: a Claude Code process that spool keeps running. There is one
  root manager for the whole board and one per task. A task's manager does the
  task's work, itself or through subagents for large or parallel items, and
  records progress on the board with the `spool` command.

## What it looks like in use

- The board lists every task as a row: what its manager is up to, its progress, what
  is next, its due date. The tasks that need you come first, and within that you drag
  them into the order that matters to you. A click opens a task as a canvas, with its
  items as cards laid out in columns by dependency. A timeline shows the tasks over
  their dates instead. Tasks, items, statuses, dependencies and dates can be changed
  by hand.
- The queue is a dock at the bottom of the board. You reorder it, add
  requests of your own, and mark each one handled once it is dealt with,
  typing a reply when a manager asked a question.
- Each manager has a chat, beside the board (half the window each, or as you drag
  the edge) or filling the window. It shows the
  manager's replies as they are written, its tool calls, and its questions when
  it wants approval for something. Messages can carry images. Typing `/` lists
  Claude Code's slash commands. The chat input shows the model and how full the
  conversation's context is.
- Chats of your own, outside the tasks: Claude Code in a folder and on a model you
  choose, with everything a manager's chat has. They are not managers, the managers
  do not see them, and they can be closed, reopened, renamed and deleted.
- Subagents a manager has running show as boxes above the chat input.
- Each chat also has a terminal: a shell in that manager's folder.
- Small meters show how much of the Claude plan's limits is used.

## The pieces

```
spool-cli ──> spool-api <── spoold ──> spool-core
                  ^
apps/desktop ─────┘ (over HTTP)
```

- [`crates/spool-core`](crates/spool-core/README.md): domain types, rules, SQL
  and migrations.
- [`crates/spool-api`](crates/spool-api/README.md): the request and response
  types of the HTTP API.
- [`crates/spoold`](crates/spoold/README.md): the daemon. It owns the
  database, serves the HTTP API and runs the managers and terminals.
- [`crates/spool-cli`](crates/spool-cli/README.md): the `spool` command, used
  mainly by the managers.
- [`apps/desktop`](apps/desktop/README.md): the desktop app, a web frontend in
  an Electron window. It is a client of spoold's HTTP API like the CLI, and
  mirrors the types of `spool-api` in TypeScript.

## Development

### Requirements

The dev shell in `flake.nix` provides everything: Rust (cargo, clippy,
rustfmt), SQLite, Node.js and Electron. With direnv it loads on entering the
folder (`.envrc`); otherwise run `nix develop`. The flake targets
`x86_64-linux`.

Claude Code (`claude`) must be installed and signed in for the managers. The
rest works without it.

### Build and run

```
cargo build
SPOOL_DB=/tmp/spool-dev.db SPOOL_ADDR=127.0.0.1:7999 target/debug/spoold
SPOOL_ADDR=127.0.0.1:7999 target/debug/spool --help
```

Build with plain `cargo build`, which builds spoold and the `spool` command together.
The managers use the `spool` next to the spoold that runs them, and
`cargo run -p spoold` or `cargo build -p spoold` would leave an older one there. Both
carry the commit they were built from: a `spool` of another build is refused by spoold
with a message saying so, spoold logs a warning when the one beside it does not match,
and the app shows it on the board.

Without `SPOOL_DB` and `SPOOL_ADDR`, spoold uses the real database and
`127.0.0.1:7878`. Use a scratch database when trying things out.

The app, from `apps/desktop/`:

```
npm install
npm run app        # build the frontend, then open it in Electron
npm run dev        # Vite dev server on localhost:5173 ...
npm run app:dev    # ... and an Electron window showing it
```

The app talks to spoold on `127.0.0.1:7878`. To point it at another one, set
`VITE_SPOOL_URL` when building or starting the dev server:

```
VITE_SPOOL_URL=http://127.0.0.1:7999 npm run app
```

### Checks

```
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
npm run check      # in apps/desktop
```

The tests need neither a running spoold nor Claude Code: they use in-memory
SQLite databases and a script that stands in for `claude`.

## Data and environment

The database is one SQLite file: `SPOOL_DB` if set, else
`$XDG_DATA_HOME/spool/spool.db`, else `~/.local/share/spool/spool.db`.

The root manager runs in a `manager` folder next to the database. A task's
manager runs in the task's own folder if it has one, else in the default task
folder from the settings, else in `manager/tasks/<id>`.

| Variable | Read by | Meaning | Default |
| --- | --- | --- | --- |
| `SPOOL_DB` | spoold | Path of the database file | see above |
| `SPOOL_ADDR` | spoold, `spool` | Address spoold listens on and the CLI calls | `127.0.0.1:7878` |
| `SPOOL_MANAGER_DIR` | spoold | Folder of the root manager | `manager` next to the database |
| `SPOOL_CLAUDE` | spoold | Executable started for a manager | `claude` |
| `SPOOL_MANAGER` | `spool` | Set by spoold for its managers (`root` or the task's id) and for a chat of the user's (`chat:<id>`) | unset |
| `VITE_SPOOL_URL` | the app, at build time | Base URL of spoold | `http://127.0.0.1:7878` |

## Status

A personal project under active development. There are no packaged releases
and no install script: it is built and run from this repository. The managers
rely on some Claude Code features that are undocumented or marked experimental,
so they may break with a new Claude Code version.

## Contributing

[`AGENTS.md`](AGENTS.md) holds the architecture in depth, the conventions and
the data model decisions. It is written for coding agents and is the place to
start for people too.
