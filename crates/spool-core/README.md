# spool-core

The domain of spool as a library: types, rules, SQL and migrations. Only
[`spoold`](../spoold/README.md) depends on it.

It must not contain HTTP or JSON, and it does not depend on `spool-api`. It has
no clock either: callers pass today's date or the current time.

## Layout

One file per domain in `src/`, with `items.rs` as the blueprint. Each holds:

- public domain types (`Item`, `ItemId`, `Status`);
- a public service struct holding the pool (`ItemService`), which owns the
  rules and the transactions;
- private SQL functions that take a connection.

| Module | Holds |
| --- | --- |
| `items` | Items, their statuses and dependencies (`ItemService`) |
| `requests` | The queue: requests to the user, who raised them and their order (`RequestService`) |
| `tasks` | Tasks, found by ref or id, and the order the user gave them (`TaskService`) |
| `chat` | Conversations with managers: sessions, messages, attached images, context usage, a manager's model and reasoning level (`ChatService`, `Scope`) |
| `standalone` | Standalone chats: their name, folder and whether they are closed (`StandaloneService`) |
| `settings` | Board-wide settings (`SettingsService`) |
| `usage` | The Claude plan's limits as last reported (`UsageService`) |
| `db` | Opening the database and finding its default path |
| `error` | The crate's `Error` and `Result`; spoold maps them to HTTP status codes |

Conventions: ids are newtypes over `i64`; fixed sets of values are enums; no
`Entity`, `DTO` or `Repository` names; no traits that exist only for mocking.

## Database

SQLite through `sqlx`. `db::open` creates the file if needed, turns foreign
keys on, uses WAL mode with a busy timeout, and runs the migrations.
`db::default_path` gives `SPOOL_DB`, else `$XDG_DATA_HOME/spool/spool.db`,
else `~/.local/share/spool/spool.db`.

Migrations are `migrations/NNNN_description.sql`. They are embedded at compile
time and run when the database is opened. Never edit one that has been applied;
add a new one.

Table rules: `STRICT` tables, `integer PRIMARY KEY` keys, enums as text with a
`CHECK` constraint matching the Rust enum, timestamps as ISO 8601 UTC text,
dates as `YYYY-MM-DD` text.

## Tests

```
cargo test -p spool-core
```

Tests run against a real SQLite database: an in-memory one with every
migration applied (`db::test_pool`). Nothing is mocked.
