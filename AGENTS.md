# spool

A workflow manager. Several parallel tasks (Jira epics) are worked on by
managers, and what they need from the user is ordered into a single queue that
is handled one entry at a time. The aim is to reduce context-switching cost.

## How to work on this project

- Discuss a step and its tradeoffs before writing code, and wait for a
  go-ahead.
- Write code in small pieces (about one file or one concept at a time) and
  explain each one.
- Keep code idiomatic Rust.
- Keep code comments to a minimum: only for constraints the code cannot show.
- Product and design decisions are recorded in `docs/design.md` (local notes, not
  committed, so the file may be absent in a fresh clone). Read it before
  design work, and add an entry when a decision is made or changed.

## Crates

```
spool-cli ──> spool-api <── spoold ──> spool-core
```

- `spool-core` (lib): domain types, rules, SQL, migrations. No HTTP, no JSON,
  no dependency on `spool-api`.
- `spool-api` (lib): request and response types with serde. No logic.
- `spoold` (bin): the daemon. Process lifecycle, config, axum routes, and
  conversion between core types and api types.
- `spool-cli` (bin): talks to spoold over HTTP, depends only on `spool-api`.

The desktop app in `apps/desktop` (a Svelte frontend in an Electron window) is another client of spoold's HTTP API. The CLI is
mainly for agents; the app offers the same changes by hand (create tasks and
items, statuses, dependencies, archive, delete).

Clients learn about changes through `GET /events`, a server-sent event stream.
A layer in `spoold/src/http.rs` emits `board_changed` after every successful
`POST`, `PUT`, `PATCH` or `DELETE`, so new routes need no extra code; clients refetch
on it. Requests stay plain HTTP in the other direction.

## Managers

Managers are Claude Code processes that spoold keeps running
(`spoold/src/manager.rs`) and that the user chats with in the app. There is one
root manager for the whole board and one manager per task; a chat's scope is
`Scope::Root` or `Scope::Task(id)`.

- A task manager does the task's work itself, and through a subagent (one item each)
  only for large or parallel items; its prompt also tells it to pick cheaper models for
  mechanical subagent work and to ask for short reports, to spare the user's plan. Items
  have no session of their own. The board is the shared memory: managers and
  subagents record progress with `spool`.
- A manager reaches the user through the queue (see "The queue" below): it
  raises a request with `spool ask`, goes on or ends its turn, and is told in
  its conversation when the user has handled it. `Managers::handled` delivers
  that message through `Manager::hear_from_queue`: like what another manager
  says it waits while the manager is busy and starts a turn when it is idle
  (`Sender` and the worker's `waiting` in `manager.rs`), and it starts the
  manager's Claude Code if need be. It goes to the manager's current
  conversation, so to the new one after a clear; one that was waiting when the
  conversation was cleared is kept and told to the new one. Such a turn is not
  reported to the root manager. A message still waiting when spoold stops is
  lost.
- The root manager treats task managers like subagents the user can also talk
  to. `spool tell <task> <message>` (`POST /chat/instructions?task=`) puts its
  instruction in the task's conversation as a `peer` message; when that turn
  ends, however it ends, the outcome is put in the root manager's conversation
  as a `peer` message naming the task (`from_task`). Turns the user started are
  not reported. A turn that Claude Code starts by itself is reported when it reacts
  to the end of a subagent that was started in a reported turn (see "Turns nobody
  asked for" below). What a manager hears from another one waits while it is busy;
  what the user types is refused then. `spool chat [task]` prints the end of a
  conversation. spoold sets `SPOOL_MANAGER` (`root` or the task id; `chat:<id>` for a
  standalone chat) for its
  managers, and `spool tell` only runs for `root`. Subagents inherit it, which
  is how what they raise in the queue is credited to their task's manager.
- Workers never call each other: a task manager's worker sends a `Report` over
  a channel, and `Managers::pass_on` hands it to the root manager.
- The seam between a manager and its agent is `spoold/src/manager/agent.rs`. The
  worker in `manager.rs` holds the orchestration (the busy flag, what waits, reports,
  unread marks, storing messages, approvals, the shared state) and knows its agent only
  as `Agent`: it starts it with a `Launch`, asks it with an `Ask` (a turn, an answer
  to an approval, an interrupt, the offer, the model, the reasoning level, the context,
  the plan's limits)
  and handles each `Event` it gives (a delta, a message, tool results, an approval, the
  turn's end, news of subagents, the model, the reasoning level, the context, the
  limits). Everything that
  knows Claude Code is the adapter under it, which nothing else can name:
  `manager/agent/claude.rs` (the process, its flags, the requests still to be answered
  and the translation both ways), `claude/protocol.rs` (the shapes of its lines) and
  `claude/usage.rs` (the plan's limits as it gives them). `Agent` is an alias of the
  adapter for now; with a second one it becomes an enum of them.
- spoold starts `claude` in its streaming JSON mode (one JSON document per line
  on stdin and stdout) when a manager is first sent a message. The root manager
  runs in the `manager` folder next to the database (or `SPOOL_MANAGER_DIR`); a
  task manager runs in the task's `dir`, else in the default task folder from
  the settings, else in `manager/tasks/<id>` (`Folders` in `manager.rs`). When
  that folder changes the manager starts a new conversation, because Claude
  Code files a conversation under the folder it ran in. `SPOOL_CLAUDE` names another executable; tests use
  `spoold/tests/fake-claude.sh`.
- `Managers` holds the started managers by scope. Each has a background task
  that owns its process; routes talk to it through a `Manager` handle, which
  sends commands over a channel and reads shared state.
- Permissions: Claude Code's auto mode (it asks only about what it judges
  risky), plus two rules: `spool` commands never ask, except
  `spool task delete`, `spool task dir` and `spool settings task-dir`, which
  always do. A question becomes an approval the user answers in the app.
- Instructions: `manager_prompt.md` (shared) plus `manager_prompt_root.md` or
  `manager_prompt_task.md`, passed at every start. The root manager's folder
  also has a `CLAUDE.md` that belongs to the user and is created once.
- `chat_sessions` records each conversation and its scope; the newest one of a
  scope is its current one. Finished messages are stored in `chat_messages`
  (user, manager, tool, peer). A tool message keeps the tool, its input and, once it
  arrives, its output (cut to 20 000 characters), matched by Claude Code's id for
  the call. A message that came through the queue is a `user` row with `from_queue`
  set; the API gives it a role of its own, `queue`, which the chat shows labelled
  "Queue". The end of a subagent is told the same way: a `peer` row with `subagent_end`
  set, which the API gives the role `subagent` (see "Subagent ends" below).
- The user can attach images to a message by pasting them into the chat input or
  dropping them on the chat; a message may be images alone. They are sent in
  `POST /chat/messages` as base64 (`images`), stored as blobs in `chat_images`, which
  go with their message, and passed to Claude Code as `image` blocks next to the text
  (`content` in `manager/agent/claude.rs`). `GET /chat` lists only their ids; the app shows each
  from `GET /chat/images/{id}`. Rules, in `spool-core/src/chat.rs`: PNG, JPEG, GIF or
  WebP, told by the file's first bytes rather than declared; at most 5 MiB each and 6
  per message. That route alone accepts a request body larger than axum's 2 MiB.
  A migration that rebuilds `chat_messages` has to carry `chat_images` over too:
  dropping the old table deletes its images through the foreign key. So a new kind
  of message is told by a column added with `ALTER TABLE ... ADD COLUMN` (as
  `from_queue` is), not by a new value in the `role` CHECK, which needs a rebuild.
- The model shown in the chat's text box, where it is also the button that changes it, is the last one Claude Code named, never a guess
  of spoold's. Claude Code names it in its answer to a `get_settings` request
  (`applied.model`), which the worker sends each time it starts Claude Code; in the
  `system` line at the start of every turn; in each of the manager's own `assistant`
  messages (not its subagents'); and in its answer when the model is changed. Claude
  Code's `initialize` answer does not say which model is in use, and the `default` in its
  list of models is Claude Code's own default, not the model the user's settings name.
- The model is stored per manager in `manager_models` (`reported`, with the user's choice
  in `chosen`), so a chat shows it after a restart of spoold or a new conversation without
  starting Claude Code. What is stored can be out of date (the user's Claude Code settings
  may have changed): it is corrected as soon as Claude Code starts. Only a manager whose
  Claude Code never ran has no model; the app then calls `GET /chat/commands` once
  (`chat.svelte.ts`), which starts Claude Code without reaching a model. Reading a chat
  (`GET /chat`, `spool chat`) starts nothing.
- Context usage: the chat input shows how full the conversation's context is, such as
  `84k / 400k` (`ChatView.context`, in tokens; the exact numbers are in the tooltip, and
  it turns to the warning colour from 80%). The numbers are Claude Code's own: its answer
  to a `get_context_usage` request with `detail: "summary"` (`totalTokens` and
  `maxTokens`), which it gives at once, also during a turn, from the usage the model last
  reported, without reaching a model. spoold never adds up `usage` itself. The worker
  asks after each of the manager's own `assistant` messages (not its subagents', one
  question at a time) and at the end of each turn, but only once a model has answered in
  that Claude Code process: before that Claude Code answers with an estimate and with the
  model's whole window, not the window it keeps the conversation within (seen with
  2.1.337: 1 000 000, then 400 000; the `result` line's `contextWindow` also says
  1 000 000). The last answer is stored with the conversation (`context_tokens` and
  `context_window` on `chat_sessions`), so it is shown after a restart of spoold without
  starting Claude Code, and a new conversation has none until its first reply.
- Slash commands: a message that starts with `/` is a command of Claude Code, which
  handles it itself. Typing `/` in the chat lists them (`SlashMenu.svelte`), from
  `GET /chat/commands`: spoold starts the manager's Claude Code if need be and sends it an
  `initialize` request, whose answer lists the session's commands (custom ones and skills
  of the folder included) and models. Starting it this way reaches no model. Left out:
  the commands Claude Code reports as terminal-only (`terminal_slash_commands` in the
  `system` line of each turn), its internal ones (`__…`) and its `/clear`, which would
  start a conversation spoold knows nothing of; spoold lists a `clear` of its own, for
  which the app starts a new conversation. A command whose hint is a plain list
  (`[on|off]`) offers those as choices.
- Prompt history: in the chat input the up arrow on the first row, and the down arrow on
  the last, walk through the prompts the user sent in the shown conversation
  (`history.svelte.ts`). They are read from the conversation's `user` messages (not its
  `queue` ones, which the user did not type), so
  nothing is stored for it and a cleared chat starts with none. Rows are the drawn ones:
  the text is laid out again in a hidden element to know where it wrapped. A recalled
  prompt that is a command does not open the command list until it is edited.
- Drafts: each chat has its own unsent input (`drafts.svelte.ts`): the text, kept in local
  storage by chat, and the attached images, kept in memory only. Sending or emptying the
  input drops that chat's draft; a message spoold did not take goes back to the chat it
  was sent from; drafts of tasks no longer on the board are dropped when the board loads.
- `/model` is not sent as a message: `POST /chat/model` sends a `set_model` request, and
  Claude Code's answer names the model now shown. It is refused while the manager is
  working. The choice holds for one Claude Code process, so the manager's worker keeps
  it and asks again each time it starts Claude Code (after a crash, a new
  conversation or a restart of spoold, since the choice is stored). There is no way yet to
  undo a choice, that is to go back to whatever Claude Code would pick by itself.
- The reasoning level (Claude Code's "effort") is shown in the chat's text box next to the
  model and chosen the same way: the button opens the slash menu on `/effort`, which lists
  the levels of the manager's model and `auto`, the model's own level. Like `/model` it is
  not sent as a message: `POST /chat/effort` (`effort`, or `null` for `auto`). What Claude
  Code (2.1.337) gives, which is all spoold relies on:
  - Each model in the `initialize` answer lists its levels (`supportedEffortLevels`, lowest
    first, among `low`, `medium`, `high`, `xhigh`, `max`; left out for a model without
    levels). They are an open list of names to spoold, not an enum.
  - The `get_settings` answer names the level in force (`applied.effort`, `null` for a
    model without levels). It is the only thing that does: no line of a turn names it. So
    the level shown is from the last time spoold asked (at each start of Claude Code and
    after each change of level or model), and a `/effort` typed with an argument the menu
    does not offer, which goes to Claude Code as a message, is not noticed.
  - An `apply_flag_settings` request with `settings: { effortLevel }` changes it in the
    running session, for the next turn (`null` goes back to the model's own level). It is
    what Claude Code's remote clients send; it merges into the settings given at launch
    (`--settings`) and leaves the rest of them alone. Its answer is a bare success, also
    for a level Claude Code does not know (nothing changes) or that the model lacks (the
    highest level the model has is used). So the adapter sends `get_settings` right after
    it and answers with the level in force (`Ask::SetEffort`, `Event::EffortSet`), and
    the worker refuses a level that was not taken and asks again for the choice that
    stood.
  - Claude Code keeps the level when the model changes and lowers it to what the new
    model has. spoold instead drops a choice the new model lacks (`model_changed` in
    `manager.rs`), which leaves the model's own level.
  The choice is stored next to the model's (`chosen_effort` in `manager_models`, with
  `reported_effort` for showing it before Claude Code runs) and asked for again each time
  Claude Code starts. It is refused while the manager is working.
- Requests to Claude Code (`control_request` lines) are answered by `control_response`
  lines carrying the same `request_id`; the adapter keeps what it is waiting for in
  `pending` and turns the answer into an event, and a route that needs the answer waits
  on a `oneshot` channel, which the worker answers.
- `GET /chat/status` lists what each started manager is doing (busy, asking),
  for the markers in the app. There, busy also covers a manager whose turn is over but
  which has a subagent running; `busy` in `GET /chat` is the turn alone, so the user can
  still write to it.
- Unread chats: a chat whose manager finished while the user was not reading it is
  marked until they do, on its entry in the chat list (a dot) and on its task on the
  board (a badge on its row in the list, in its header once opened, and on its row or
  box on the timeline).
  - The mark is the `unread` column of the scope's current conversation in
    `chat_sessions`: `finished`, `failed` or null (`Unread` in `spool-core/src/chat.rs`).
    It is stored, so it holds across restarts of spoold and of the app, and a new
    conversation (Clear, a changed folder) has none.
  - The worker sets it at the end of every turn (`mark` in `manager.rs`), whoever
    started the turn: the user, another manager, the queue, or Claude Code itself after
    a background subagent (unless the manager said nothing in it). A turn that ended in an error, a crash of Claude Code or a
    Claude Code that could not start is `failed`. A turn the user stopped leaves no
    mark. It is set before the manager shows as idle.
  - spoold cannot know which chat is in front of the user, so the app says so:
    `POST /chat/seen` clears the mark and starts no manager. The app calls it whenever
    the chat being read has a mark (an effect in `chat.svelte.ts`). Being read means:
    the selected chat, with the panel open and on the conversation rather than the
    terminal, in a window that is visible and focused (`chat.attended`). So the shown
    chat is marked too while the window is away, until the user comes back.
  - `GET /chat/status` carries it (`unread`), also for a chat whose manager was not
    started since spoold started, which is then listed as idle.
  - In the markers, asking comes first, then busy, then failed and unread.
  - `POST /chat/seen` is kept out of the layer that emits `board_changed`
    (`routes::chat::unannounced`); it emits `chat_changed`, and only when there was a
    mark to clear.
- Subagents (`spoold/src/manager/subagents.rs`, `Subagents.svelte`): each one the manager
  starts with Claude Code's `Agent` tool is a box above the chat input, with its
  description, model, running time, token count and, when opened, its latest steps. They live
  in the manager's in-memory state and come with `GET /chat` (`subagents`); only how
  each ended is stored, so a restart of spoold, a crash of Claude Code or Clear leaves
  none running. What Claude Code (2.1.337) writes, which is all spoold relies on and which
  the adapter turns into events for the list in `subagents.rs`:
  - `system` lines with a `subtype`: `task_started` (`task_id`, `tool_use_id` of the
    `Agent` call, `description`, `task_type`: `local_agent` for a subagent, `local_bash`
    for a background shell command, which is ignored), `task_progress` at each tool use
    (`usage.total_tokens`, `usage.tool_uses`) and `task_notification` at the end
    (`status`: `completed`, `failed` or `stopped`; `usage` unless stopped).
  - The subagent's own `assistant` and `user` lines, with `parent_tool_use_id` set to the
    `Agent` call's id. They feed the box (the last five tool calls, their results, the
    last text) and are kept out of the conversation. Its token stream is not passed on.
    A subagent reports through a `SubagentHandback` tool call, shown as its last message.
  - A foreground subagent's end is also the `Agent` call's tool result. A background one
    (`run_in_background`, which Claude Code may choose by itself) returns "Async agent
    launched" at once and outlives the turn; when it ends, Claude Code starts a turn of
    its own for the manager to react. So only `task_notification` says a subagent ended.
    With two in the background, the second ended during the turn about the first, and
    Claude Code then wrote an empty turn, the turn about the second, and an empty turn.
  - An interrupt (`POST /chat/stop`) stops every subagent, background ones too, each with
    a `task_notification` of `stopped`.
  - The model (`model` on a subagent in `GET /chat`) is the one Claude Code names in the
    subagent's own `assistant` lines (`message.model`, the full name, such as
    `claude-sonnet-5-5` under a manager on `claude-haiku-5-5`), so it is known from the
    subagent's first reply; a name in angle brackets (`<synthetic>`) is skipped as for
    the manager. Until then it is the `model` of the `Agent` call's input, when the
    manager gave one: a short name (`sonnet`), which the adapter keeps by call id until
    `task_started` names the call (`SubagentNews::Started`). The real name replaces it;
    there is never more than one. The `task_*` lines name no model. With neither, none is
    shown. The box shows it without `claude-` and a trailing date (`modelLabel` in
    `subagent.ts`; the full name is in the tooltip), in the text's colour when it is not
    the manager's model.
  - The token count is Claude Code's `total_tokens`: the size of the subagent's latest
    request (its whole context, cached or not) plus the reply, not a sum over requests.
  - A task manager's subagent is linked to the board item it works on, when that can be
    told (`item_id` on a subagent in `GET /chat`). Two things name the item: the
    description, which the task manager's prompt asks to begin with the item's id
    (`#12 Add the export endpoint`), and the first `spool start`, `spool done` or
    `spool block <id>` among the subagent's Bash calls. What the subagent ran wins over
    the description and is not replaced afterwards. `subagents.rs` only reads the ids;
    the worker checks, through `ItemService`, that the item exists and belongs to the
    manager's task before the link is recorded, so the root manager's subagents are
    never linked. A command line is not parsed like a shell would: it is cut at `&&`,
    `;`, `|`, brackets and new lines, quotes are dropped, and a piece counts when it
    starts with `spool` (after variables, or inside `bash -c`); an id in a variable is
    not recognised. The link is in memory with the subagent. The box shows the item
    (a click moves the board to its card, through `ui.reveal`), and the item's card says
    `working` while the subagent runs: `GET /chat/status` lists, per manager, the
    `items` its running subagents work on.
  A step or a count is announced at most every half second (`PROGRESS_INTERVAL`), a start
  or an end at once. The app counts running times itself, from `started_at`. An ended
  box leaves 20 seconds after the end unless it is open, and at the next message to the
  manager; spoold forgets it after five minutes.
- Subagent ends: when a subagent ends, the worker stores a message in the conversation
  (`record_end` in `manager.rs`, `append_subagent_end` in core): the API role `subagent`,
  with `subagent` (its id, description, linked item, model and `finished`, `failed` or
  `stopped`) and, as the body, its report. The report is the last thing the subagent
  wrote, which with Claude Code 2.1.337 is its `SubagentHandback` message (cut to 20 000
  characters; it may be empty). The stored row is a `peer` row with `subagent_end`,
  `subagent_id`, `subagent_description` and `subagent_item_id` (migration 0018) and
  `subagent_model` (migration 0021; null on older rows and when no model was known).
  - Where it goes: a subagent the manager waits for (its `Agent` call has not returned)
    is recorded at once, so inside the turn, after the call and before what the manager
    says next. One that runs in the background (its call returned while it ran,
    `call_returned` in `subagents.rs`) is recorded at once when the manager is idle, and
    else when the turn in progress ends: Claude Code reacts to it only then, with a turn
    of its own, so the end sits right above the reply it gets. Seen with 2.1.337 for a
    turn without tool calls; whether a notification can reach a turn that is still
    using tools is not known.
  - The user pressing Stop stops every subagent; those ends are not recorded (the boxes
    say `stopped`). Neither are the ends that come of Claude Code exiting or of Clear. A
    subagent that was stopped otherwise is recorded as `stopped`.
  - The tool message of the `Agent` call that started a subagent names it
    (`started_subagent` in the API, `subagent_id` on the row, set when `task_started`
    arrives).
  - In the app (`SubagentEnd.svelte`): a labelled entry, "Subagent finished" (or failed,
    stopped) with the description, the item and the model as in the box, and the report, rendered
    as markdown, closed until asked for. Each subagent of a conversation has a colour
    (`subagentHues` in `subagent.ts`: the task colours in turn, in the order the
    subagents appear in the conversation), shown on its box, on its end and on the label
    of the call that started it. A box of a subagent the conversation does not name has
    none.
  - `spool chat` prints `subagent finished (<description>): <report>`.
- Turns nobody asked for: Claude Code starts a turn by itself when a task in the
  background has ended (a subagent, a shell command), without a `user` line. Every turn
  starts with a `system` line of subtype `init`, which the adapter passes on as
  `Event::TurnStarted`; one that arrives while the manager is idle is such a turn. The
  worker then marks the manager busy, so typing is refused and Stop works as in any turn,
  and the turn ends like any other (`OwnTurn` in `manager.rs`).
  - Claude Code 2.1.337 also writes empty ones (`init`, then a `result` with no text):
    a turn in which the manager said nothing leaves no unread mark and no report.
  - The first message of such a turn is stored with `starts_turn`, since no message of
    anyone's says that a turn starts there.
  - Reports to the root manager: a subagent started in a turn the root manager asked for
    is remembered (`owed`); when its end is recorded and it ran in the background, the
    next turn Claude Code starts is reported like the turn that started it. Which
    turn reacts to which end is not said by Claude Code: it is taken to be the next one
    it starts, so a message that gets in between shifts the report to a later turn.
  - Lines of a turn that arrive without an `init` are stored as before and leave the
    manager idle. An `init` that no `result` follows leaves it busy until Stop.
- Replies in the app (`entries` in `Chat.svelte`): what the manager says and does in one
  go is one reply. A reply starts after a message of someone else (the user, another
  manager, the queue, a subagent's end) and at a message with `starts_turn`; its first
  entry is headed by its time, small, and by a line across when the reply above is the
  manager's too. The time of a user message and of a subagent's end is in its tooltip.
- A working manager emits events many times a second, so the app keeps its reloads cheap:
  they are coalesced (`coalesce.ts`), messages already shown keep their objects and their
  rendered markdown, the draft is redrawn at most every 100 ms, and a board reload that
  brought nothing new changes nothing. The shown conversation is reloaded at most once a
  second while changes keep coming (`RELOAD_MS` in `chat.svelte.ts`): at once after a quiet
  moment or after something the user did, else when the second is over. Each reload still
  reads the whole conversation.
- The conversation follows what arrives only while the user is at its end
  (`follow.svelte.ts`). A move up, told from the log's `scroll` and `wheel` events, stops
  that until they are back within a few pixels of the end, send a message, change chats
  or click the round button shown meanwhile, which has a dot when something arrived.
- Choosing a chat (`selectChat`) empties the conversation and reads the new one
  (`chat.loading` until it is read). Meanwhile nothing is shown in its place: neither
  the chat that was left nor the words for an empty chat. Once read, the conversation
  fades in (`arriving` in `Chat.svelte`, `--chat-in`), already at its end, together
  with what the reading brought: the folder, the model, the reasoning level, the
  context and the subagents. The name, the input and its draft change at once, and the
  input has the focus. Reloads of the shown chat and a reply being written fade nothing.
- In the app the chat is chosen explicitly and the board follows it, never the
  other way round (`chat.svelte.ts`, `Chat.svelte`): choosing a task's chat opens that
  task on the board, choosing the main manager's goes back to every task, and a
  standalone chat leaves the board where it is (`follow` in `Board.svelte`).
- The docked chat and the board split the window in two halves. The chat's left edge
  can be dragged; what is remembered (local storage, `spool.chat.share`) is the chat's
  share of the window's width, not pixels, so it holds when the window changes size.
  The chat is at least 320 px wide and leaves the board 360 px. In Focus the chat covers
  the window, and closed it leaves it all to the board.
- Routes, all taking `?task=<ref or id>` for a task's manager or `?chat=<id>` for a
  standalone chat (neither is the root manager, both are refused; `ScopeQuery` in
  `spoold/src/routes/scope.rs` reads them for every such route): `GET /chat`,
  `POST /chat/messages`, `POST /chat/approval`, `POST /chat/stop` (interrupt the
  reply in progress), `POST /chat/conversations` (start a new one), `GET /chat/commands`,
  `POST /chat/model`, `POST /chat/effort`, `POST /chat/seen`; and `GET /chat/images/{id}`, which takes no task. The `chat_changed` and `chat_delta` events carry
  `task_id` and `chat_id` (both `null` for the root manager), as do the entries of
  `GET /chat/status`.

## Standalone chats

A standalone chat is a third kind of chat, next to the root manager and the task
managers: Claude Code in a folder of the user's, belonging to no task
(`Scope::Standalone(id)`, `spool-core/src/standalone.rs`, table `standalone_chats`).
It is not a manager and does not get the manager instructions.

- Created in the app with the `+` of the chat bar (`NewChat.svelte`): a folder, which
  must exist (the default task folder is proposed), and a model, from the list the root
  manager's `GET /chat/commands` gives, or Claude Code's own default. The chosen model is
  stored like a manager's (`manager_models`) and asked for when Claude Code starts.
- Its name is the last part of the folder, with a number when another chat, open or
  closed, has it (`spool 2`). It can be renamed at any time, from the chat's header;
  renaming never checks for doubles.
- Everything a chat has works for it through the same code, because all of it is keyed
  by scope: the conversation, images, slash commands, the model, context, subagents,
  approvals, the terminal, drafts, history, the unread mark. `chat_sessions`,
  `manager_models` and `requests` each have a `standalone_id` beside `task_id`.
- Its instructions are `chat_prompt.md` alone: where it runs, that it may read the board
  with `spool`, and that it reaches the user through the queue.
- It is private to the user. The root manager is not told of its turns, `spool tell` and
  `spool chat` take tasks only, and no command lists the chats; `spool queue` shows what
  one raised as "a chat of the user's". This holds for the CLI, which is what managers
  use; the HTTP API itself has no notion of who calls.
- spoold sets `SPOOL_MANAGER=chat:<id>` for it, so `spool ask` raises a request as the
  chat (`Raiser::Manager(Scope::Standalone(id))`, stored as `raised_by = 'standalone_chat'`).
  The queue card names the chat, and handling the request puts the answer in the chat's
  conversation, reopening the chat if it was closed.
- Closing (`PUT /chats/{id}/closed`) hides it: its Claude Code and its terminal are
  stopped, the conversation is kept, it is in no status list and takes no message
  (`StandaloneService::find_open` refuses with `ChatClosed`). The creation dialog lists
  the closed chats, to reopen or to delete for good (`DELETE /chats/{id}`), which removes
  the conversations, messages, images, model and requests through the foreign keys; the
  app drops its draft.
- Routes: `GET`, `POST /chats`, `PATCH /chats/{id}` (rename), `PUT /chats/{id}/closed`,
  `DELETE /chats/{id}`.
- In the app the three kinds are told apart by a mark (`ChatIcon.svelte`: a board, a
  diamond in the task's colour, a speech bubble) in the bar (`ChatBar.svelte`) and in the
  header. A standalone chat's entry shows its name and the end of its folder, and has a
  dashed outline. Showing one leaves the board where it is.
- A chat cannot be attached to a task yet. Nothing prevents it: a chat's rows are found
  by `standalone_id` alone.
- Folders are chosen with the system's dialog in the Electron window:
  `electron/preload.cjs` exposes one function, `spoolShell.pickFolder`, which asks the
  main process (`pick-folder`) to show it. The page has no access to Node
  (`contextIsolation`, no `nodeIntegration`, `sandbox`). In a plain browser there is no
  bridge and the field (`FolderField.svelte`) is typed into.

## Terminals

Each chat also has a terminal: a shell (`$SHELL`) that spoold runs in a
pseudo-terminal in the folder of that chat's manager (`spoold/src/terminal.rs`).
It is separate from the manager's Claude Code process.

- `GET /terminal?task=&cols=&rows=` upgrades to a WebSocket. Output arrives as
  binary frames; the client sends `ClientMessage` (input, resize) as JSON text.
- Only the app may connect: the route checks the `Origin` header against
  `ALLOWED_ORIGINS`, because CORS does not cover WebSockets.
- A shell starts when its terminal is first opened and keeps running unseen; the
  last 256 KiB of output are replayed to whoever opens it again. It ends with
  spoold, when its task is deleted, or when its folder changes.
- In the app: `Terminal.svelte` (xterm.js), shown in the chat panel in place of
  the conversation (`chat.mode`).

## Builds

spoold and the CLI must come from the same build, since the managers' instructions are
compiled into spoold and name the CLI's commands.

- `spool_api::BUILD` is the commit the workspace was built from (first 10 characters),
  set by `crates/spool-api/build.rs`, which runs again when the checkout's `HEAD` or its
  log changes. Outside a git checkout it is the package version. Changes that are not
  committed do not change it.
- The CLI sends it in the `x-spool-build` header of every request, and prints it for
  `spool --version`. A layer in `http.rs` (`refuse_other_builds`) answers another build
  with `426` and a message saying to rebuild both, before any route. Requests without the
  header (the app, `curl`, a CLI from before this) are served.
- spoold runs `spool --version` with its managers' `PATH` (`spoold/src/cli.rs`) when it
  starts, logging a warning, and for each `GET /health`, whose `cli` field is `ok`,
  `mismatch` (with what was `found`) or `missing`. The app reads it when the event stream
  connects and once a minute (`cli.svelte.ts`) and shows a warning on the board.

## Settings

Board-wide settings are rows in the `settings` table (`spool-core/src/settings.rs`),
read and saved as one document through `GET` and `PUT /settings`. So far:
`default_task_dir` (`spool settings`, `spool settings task-dir <path>|--clear`).

## Plan usage

How much of the user's Claude plan is used: for each limit the plan has (the session's
five hours, the week, a week's limit on one model), the percentage used, when it resets
and whether it is reached. The plan belongs to the account, so there is one set of
figures for the whole board, whichever manager's Claude Code they came from. They are
rows of `plan_limits` (`spool-core/src/usage.rs`), kept by `PlanUsage` in
`spoold/src/usage.rs`, so they are shown after a restart of spoold. `PlanUsage` is handed
limits; reading them from what Claude Code writes is the adapter's
(`spoold/src/manager/agent/claude/usage.rs`).

- Claude Code (2.1.337) gives them in two ways, which is all spoold relies on:
  - Its answer to a `get_usage` control request, which its schema calls experimental.
    spoold sends it with `skip_behaviors` (no scan of local transcripts) and `detached`
    (answered during a turn too). Claude Code reads the figures from claude.ai itself,
    without reaching a model, in about a third of a second. Used: `rate_limits`, with
    `five_hour`, `seven_day`, `seven_day_opus`, `seven_day_sonnet` and
    `seven_day_oauth_apps` (each `null`, or `utilization` as a whole percentage,
    `utilization_precise` to one decimal and `resets_at` as ISO text) and `model_scoped`
    (the same with a `display_name`); and `rate_limits_available`, false for an account
    without a plan. A limit is reached when `utilization` is 100: the precise figure of a
    blocked account can read just under.
  - A `rate_limit_event` line during a turn, when the figures moved. Used from its
    `rate_limit_info`: `unifiedWindows.five_hour` and `.seven_day` (`utilization` as a
    fraction, `resetsAt` in seconds since 1970, `status`), which the schema marks as
    internal, and at the top `status` with `rateLimitType`: `rejected` when requests are
    refused because of that limit. Only `allowed` lines were ever seen; the refused ones
    are read as the schema describes them.
- An answer replaces every limit; a line updates the session and the week and leaves the
  others. Once a limit's reset time has passed, its figure is no longer served.
- Claude Code is asked when a manager starts it, at the end of each turn, and when
  `GET /usage` is read, but at most once a minute for all managers together (`FRESH`).
  `GET /usage` has the root manager's Claude Code asked, started if need be, and waits
  for the answer; when there is none, it serves what is kept, and each limit says when it
  was read (`read_at`).
- The `usage_changed` event tells clients to read `GET /usage` again. The app also reads
  it every five minutes (`usage.svelte.ts`), which keeps the figures current while no
  manager works.
- In the app (`PlanUsage.svelte`): a button-sized block at the end of the board's
  buttons, and in the chat's header when the chat fills the window. It shows a small
  gauge per limit and names one limit, a reached one or else the most used; hovering it
  or giving it the focus opens a card with a row per limit (meter, percentage, reset
  time). From 80% a limit is in the warning colour, and the block adds its reset time; a
  reached one reads `limit reached` in red; figures over 15 minutes old are dimmed. Each
  row's tooltip has the reset time and the age. On a narrow board the block shows the
  figure alone (`brief`).
- `spool usage` prints the same for the managers, whose shared prompt names it. What they
  do with it is still to come.

## The board

The board is the left part of the window: every task at once, or one task with its
items. `ui.view` says how every task is shown: as a list (the default) or on a timeline.
The buttons at the top, the list and the dock are one distance (`--side`, 1rem) from the
board's edges.

### The list

Tasks are not linked to each other, so where one sits among the others means nothing:
all of them at once are a list of rows (`TaskList.svelte`, `TaskRow.svelte`), plain
elements that scroll, not a canvas. A canvas is for one task (its items depend on each
other) and for the timeline (a place there is a date).

- The rows are as wide as the board lets them: they start and end where the dock does,
  and end where the buttons do. The board gives them their width (`--rows-width`) so
  that it is the same with and without a scrollbar, which is right of them. The title's
  column takes the room that is left; the others are as wide as what they hold.
- A row is one line, 56 px high, so that about ten fit above the dock in a window 900 px
  high: the task's colour, key and title (16 px, the rest 13 px), what its manager is up
  to (needs you, working, failed, unread: `managerState` in `board.svelte.ts`, drawn
  by `ManagerPill.svelte`), a bar with done/total, the item being worked on or the next
  one, how many requests about it are in the queue, and the due date (plain; amber
  within three days; a red pill when past). Archived tasks are not listed.
- The rows share one grid (`subgrid`), so each kind of thing is a column down the list,
  and a column that no row fills takes no room. A narrow list leaves out the least
  telling first, so that the title keeps its room (container queries in
  `TaskRow.svelte`): the next item under 900 px, the queue under 720 px, the bar under
  560 px, and at last the manager's state shrinks to its dot. At the default half of a
  1400 px window the next item and the queue are left out: with them the title would be
  cut to a few words.
- Order: rows are grouped by how much they need the user (`attention`): the manager
  waits for an answer or failed; left something unread; is working; the other open
  tasks; the done ones, dimmed. Within a group they are in the user's own order, which
  spoold keeps (`position`, see "Data model decisions"). The group follows from the
  task's state, so a task that changes state moves to its new group, at the place its
  position gives it there. A group has no heading, only a gap above it: the rows of the
  first three say what they are with their state, and headings cost five lines.
- Dragging a row moves it within its group and saves its position when it is dropped
  (`PUT /tasks/{task}/position`). It takes the place of the row of its group nearest to
  the pointer, so a drag towards another group ends at the edge of its own. Alt with an
  arrow key does the same from the keyboard. The app works out the position among all
  tasks from the row's new neighbour (`saveTaskPosition`), because spoold also counts
  the archived tasks.
- A row is made once: the list's order is one text (`order` in `TaskList.svelte`), so a
  reload of the managers' states that moves no row goes through no row.
- A click on a row (or Enter) opens the task (`ui.opened`), which then is the board:
  see "An opened task". "← All tasks" and Escape (outside a text field and the chat) go
  back, and the list is where it was scrolled to.
- A row's `⋯` button, or a right click on the row, opens the task's menu (`TaskMenu`):
  title, ref, dates, link and folder, new items, chat, done, archive, delete.
- `board.tasks` is in the user's order, so the chats of the tasks are listed in it too.

### An opened task

An opened task is the board, not a thing on it: there is no box around its items, and
nothing to move but the items.

- Its header is a band across the top that never moves (`TaskHeader.svelte`): "← All
  tasks", the task's colour, key and title, its manager's state, done/total with a bar,
  the due date, the folder, "+ Item" and `⋯` for the task's menu. The board's own
  buttons are in the same band: right of the header where both fit in one row, else in
  a row above it (`.head` in `Board.svelte`, a flex box that wraps in reverse).
- Under the band the canvas (`.canvas`) runs down to the top of the dock, in the
  task's tint. The board is a column there, so that the canvas has that size itself:
  Svelte Flow then keeps the view inside it, and no card can lie under the header or
  the dock. For the list and the timeline the canvas fills the board and the buttons
  lie over it.
- The item cards have no parent node (`taskLayout`). The view cannot leave the cards'
  bounding box plus a margin (`translateExtent`): a task that fits in the canvas stays
  in its middle and cannot be moved; a larger one stops at its ends. The zoom goes from
  the whole task (never above 1) to 1.6. Svelte Flow reads these limits for moving by
  hand only when it starts, so the board hands it each change (`setMinZoom`,
  `setTranslateExtent` of its store). The views the board sets itself are not checked
  by Svelte Flow: `within` does the same sum.
- A task opens whole if that takes a zoom of 0.85 or more (`WHOLE_ZOOM`), never
  magnified; a larger one opens at zoom 1 on its item in progress or its next one
  (`taskHome`). Showing one item (a queue card, a subagent's item in the chat:
  `ui.reveal`, `focusItem`) centres it at zoom 1 as far as the task's ends allow.
- When the canvas changes size (the window, the chat) the view is brought back inside.
- A task without items says so, with a button that opens the header's "+ Item" form
  (`ADD_MENU`).
- Dragging a card is only a gesture: it goes back to its place, unless it is dropped on
  the dock, which queues it.

### Coming into view

A view that takes another's place fades in; the one it replaces is gone at once, so the
two never overlap and a click cannot land on the one that leaves. The times, the easing
and the rise are variables in `app.css` (`--view-in` 160 ms, `--chat-in` 140 ms,
`--ease-out`, `--view-rise` 4 px), with the two keyframes (`fade-in`, `view-in`). Only
`opacity` and `transform` are animated. With `prefers-reduced-motion` nothing moves and
the fade lasts 1 ms: it still ends, which the chat waits for.

- The list fades in and rises each time it is put on the page (an animation of `.list`):
  back from a task, and from the timeline. Its scroll position is set before it shows.
- An opened task: its header and the band behind it fade in, and the canvas fades in and
  rises. The canvas stays on the page from task to task, so its animation is played
  again by hand (`enter` in `motion.ts`, the `entering` class), after the view has
  been set: the cards are never seen at another view. The header is made anew per task
  (`{#key}`). Moving within the opened task (a queue card of the same task) glides the
  view as before and fades nothing. The board's own buttons do not fade.
- The timeline is not animated when it is switched to.
- A chosen chat: see "Managers".

### A task's items

`apps/desktop/src/lib/layout.ts` places a task's item cards in columns by dependency
depth and builds the edges with them (`laneOf`, `cardsLayout`): from the canvas's
origin for an opened task, inside the task's box on the timeline (`boxLayout`).

- A dependency that skips columns gets a thin slot in each column it skips, so its edge
  runs between the cards there. `RouteEdge.svelte` draws the edge through those slots.
- The slots of each column are reordered to reduce crossings (barycentre sweeps).
- The edges of one card leave and reach its side spread apart, in the order of where they go.
- Hovering a card, or opening its menu, lights its own dependencies and dims the rest of
  its task (`emphasis` and `nearFocus` in `board.svelte.ts`).

### The timeline

Every task is a row on a time axis, from its start date to its due date
(`timelineLayout`). The wheel moves through time; the zoom is the board's.

- A task is a box over its dates (`TimelineTask.svelte`). Tasks are laid out in one of
  two ways (`ui.far`): with their items where those stay readable with every task in
  the window (`timelineFits`), else as summaries (`TimelineRow.svelte`), low rows
  without item nodes. A click on a task lays the items
  out and moves to it; "← Timeline" and Escape go back.
- A summary's text is laid out at its size on screen and enlarged with a transform by
  `--summary-scale`, which the board sets in steps of 1.5 as the canvas is zoomed out.
  The text therefore stays readable. What is shown depends on the room left (container
  queries on the row's size).
- A summary's text stays in the window while its row is (`--view-left`, the only style
  the board sets on every move of the canvas).
- Dragging a row's right edge moves the due date.

A `working` dot (in the list and on the timeline) steps between two colours
(`step-end`) instead of fading: it may stay on for long, and a stepped colour costs no
redraw in between.

## Domain layout

Each domain is one file in `spool-core/src/`, with `items.rs` as the blueprint:

- public domain types (`Item`, `ItemId`, `Status`);
- a public `ItemService` struct holding the pool, which owns the rules and the
  transactions;
- private SQL functions that take a connection.

Conventions:

- No `Entity`, `DTO`, `Controller` or `Repository` names, and no traits that
  exist only for mocking. Test against a real SQLite database.
- Ids are newtypes over `i64` (`ItemId`).
- Fixed sets of values are typed enums, not user-configurable.
- Core defines its own error type; spoold maps it to HTTP status codes.

## Database

- SQLite through `sqlx`, opened in `spool-core/src/db.rs` with foreign keys on,
  WAL mode and a busy timeout.
- Location: `SPOOL_DB`, else `$XDG_DATA_HOME/spool/spool.db`, else
  `~/.local/share/spool/spool.db`.
- Migrations live in `crates/spool-core/migrations/` as
  `NNNN_description.sql`, are embedded at compile time and run at startup.
  Never edit a migration that has been applied; add a new one.
- Tables are `STRICT`. Primary keys are `integer PRIMARY KEY`. Enums are text
  with a `CHECK` constraint matching the Rust enum. Timestamps are ISO 8601 UTC
  text.

## The queue

The queue is the user's inbox. An entry is a request (`spool-core/src/requests.rs`,
table `requests`; "queue item" in what managers and the user read): what is
needed from the user, raised by a manager or by the user.

- A request has its text, who raised it (`Raiser`: the user, the root manager,
  a task's manager or a standalone chat), optionally the task it is about and one item of that
  task, and its place in the queue. It is not tied to an item: an item can have
  several requests, at once or over time, and its status does not touch them
  (a done item's requests stay).
- The task defaults to the item's task, else to the task of the manager who
  raises it. An item named together with another task is refused.
- Who raises: `spool ask` reads `SPOOL_MANAGER`; without it the request is the
  user's. A subagent's request is therefore its task manager's.
- "Handled" (`POST /queue/{id}/handled`, with an optional `reply`) deletes the
  request and, if a manager raised it, tells that manager:
  `Queue item "<text>" handled by the user`, followed by ` with note: <reply>`
  when there is one. The manager prompts rely on these words. Nobody is told
  about the user's own requests. `spool handled` is refused when
  `SPOOL_MANAGER` is set: handling is the user's.
- "Withdraw" (`DELETE /queue/{id}`, `spool withdraw`) deletes a request without
  telling anyone, for one that stopped applying. It is not checked that the
  one who withdraws raised it.
- Handled and withdrawn requests are not kept; the conversation of the manager
  who was told is the record.
- Deleting a task deletes the requests about it and those its manager raised;
  deleting a standalone chat deletes those it raised.
  Deleting an item keeps its requests, without the item, so that the manager
  who asked still gets its answer.
- Order: a request goes to the end, the front or a position
  (`POST /queue`, `position`). Agents never reorder existing entries; the user
  does, in the app (`PUT /queue/{id}/position`), so the CLI has no move
  command. The stored `position` only orders the rows and may have gaps (a
  deleted task leaves some); the place counted from 1 is worked out when
  reading.
- In the app (`QueueDock.svelte`): a card shows the text, who raised it (the
  task's key, or "Manager" for the root manager) and the item's title; a click
  opens the item, else the task, on the board. Cards are all the same size: the text
  is cut after three lines, and a card whose text is cut has a button that shows the
  whole of it above the dock, which moves nothing (one at a time; Escape closes it).
  "Handled" is one click; on a
  manager's request a reply field sits next to it, sent with the click or with
  Enter. "+" adds a text-only request of the user's own. On the board, an
  item's "Queue →" button, or dragging its card onto the dock, raises a request
  of the user's own about it, with the item's title as text; an item with open
  requests shows its place in the queue instead.

## Data model decisions

- A task groups work items. Every new item belongs to a task (`spool add`
  needs `--task`); something to do that belongs to no task is a request in the
  queue. Older databases still hold items without a task: they are kept, listed
  by `spool list`, and not shown in the app.
- Task statuses: `open`, `done`, `archived`, set by hand. Progress
  (not started, in progress, blocked) is derived from a task's items, never
  stored. An archived task leaves the board and the list of chats, while its manager,
  conversation and queue requests stay as they are; the board's "Archived" button
  (`ArchivedTasks.svelte`) lists the archived tasks, to reopen (back to `open`) or delete.
- Tasks have an order, which is the user's own: what matters most first. Each has a
  `position`, counted from 1 among all tasks, archived ones included, without gaps
  (deleting a task closes the gap). A new task goes last. `GET /tasks` and
  `spool task list` give the tasks in that order. Only the user changes it, by dragging
  a row of the app's list (`PUT /tasks/{task}/position`, `TaskService::move_to`), so
  the CLI has no command to move a task, as for the queue.
- A task's `ref` is an optional, unique short key (such as a Jira epic key).
  The Rust field is `reference` because `ref` is a keyword.
- Dates without a time (`start_date`, `due_date`) are `YYYY-MM-DD` text and
  `NaiveDate` in Rust. Core has no clock: callers pass today's local date.
- A task may have a `dir`: the folder its work happens in, an absolute path.
  spoold checks that it exists; core only stores it.
- A task's title, ref, link and dates are changed together through
  `PATCH /tasks/{task}` (`spool task edit`): a field left out stays as it is and
  `null` clears one that can be empty. The rules of a new task apply to the result.
- Colours are a frontend concern, derived from the task id.
- Item statuses: `todo`, `in_progress`, `blocked`, `done`.
- An item's title is changed through `PATCH /items/{id}` (`spool edit <id> <title>`).
  An item cannot move to another task.
- Several items can be in progress at once (agents work in parallel). The
  queue is what needs the user's attention, handled one at a time.
- An item may depend on other items of the same task only. Loops are refused.
  Starting an item whose dependencies are unfinished is allowed, with a warning.
- Deferred: linking items to herdr agent sessions.

## Commands

The dev shell comes from `flake.nix` through direnv. Python is not available.

```
cargo build
cargo clippy --workspace
SPOOL_DB=/tmp/spool-dev.db SPOOL_ADDR=127.0.0.1:7999 target/debug/spoold
```

Always build with plain `cargo build`: `cargo run -p spoold` and `cargo build -p spoold`
leave an older `spool` next to the new spoold, and the managers use that one.

Use `SPOOL_DB` when running locally so the real database is not touched.

The desktop app is a web frontend in an Electron window
(`apps/desktop/electron/main.cjs`). From `apps/desktop/`, `npm run app` builds it
and opens it; `npm run app:dev` opens the Vite dev server (`npm run dev`) instead.
The `electron` binary comes from the dev shell. The app talks to spoold on
`127.0.0.1:7878`; set `VITE_SPOOL_URL` to point it at a spoold on another port, for
example one started on a scratch database. The built app is served from the
`spool://app` origin, which spoold allows for its API and its terminals.

The shell is Electron and not Tauri because Tauri's webview on Linux, WebKitGTK,
redraws the whole window for every frame of an animation, which made the app lag.
