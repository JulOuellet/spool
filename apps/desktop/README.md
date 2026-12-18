# spool desktop app

The app you use spool through: the board, the queue, the chats with the
managers and their terminals. It is a Svelte 5 frontend built with Vite and
shown in an Electron window.

It is a client of [`spoold`](../../crates/spoold/README.md)'s HTTP API and
holds no data of its own, apart from a few interface preferences in the
browser's local storage (the chat's share of the window, unsent drafts). spoold must be
running.

## Scripts

Run from this folder. Node.js and the `electron` binary come from the
repository's dev shell; `npm install` fetches the rest.

| Script | Does |
| --- | --- |
| `npm run app` | Build the frontend into `dist/`, then open it in Electron |
| `npm run dev` | Start the Vite dev server on `localhost:5173` (the port is fixed) |
| `npm run app:dev` | Open an Electron window on the dev server, which must be running |
| `npm run build` | Build the frontend only |
| `npm run preview` | Serve the built frontend with Vite |
| `npm run check` | Type-check the Svelte and TypeScript sources (`svelte-check`, `tsc`) |

`npm run check` needs neither spoold nor a window, so it is the check to run
after a change. There are no frontend tests.

## Built mode and dev mode

`electron/main.cjs` is the Electron side: one window. `electron/preload.cjs`
gives the page one function, `spoolShell.pickFolder`, which has the main
process show the system's folder dialog; the page has no other access to Node.
In a plain browser the function is absent and folders are typed.

- Built (`npm run app`): the window loads `spool://app/`. The `spool` scheme is
  registered by the shell and serves the files of `dist/`. A scheme of its own
  gives the app an origin that spoold can recognise; a `file://` page has none.
- Dev (`npm run app:dev`): the window loads `http://localhost:5173`, with hot
  reloading.

spoold accepts exactly these two origins, for its API and for the terminal
WebSocket. A page served from any other address is refused.

## Which spoold

The app calls `http://127.0.0.1:7878`. `VITE_SPOOL_URL` names another one. Vite
reads it at build time, so set it on `npm run app` or `npm run dev`:

```
VITE_SPOOL_URL=http://127.0.0.1:7999 npm run app
```

## Where things are

Everything is in `src/lib/`. `src/App.svelte` only places the board, the chat,
the settings page and the list of archived tasks.

| Files | Hold |
| --- | --- |
| `api.ts` | The HTTP client, the event stream, and the types, mirrored by hand from the `spool-api` crate |
| `board.svelte.ts` | Store: tasks (archived ones apart) and items, kept current through the event stream |
| `Board.svelte` | The board: the list of every task, one opened task, or the timeline, with the buttons above and the queue below |
| `TaskList.svelte`, `TaskRow.svelte` | Every task as a list of rows, grouped by how much each needs you and reordered by dragging |
| `TaskHeader.svelte` | The opened task across the top of the board: the way back, what it is, how far along, and its buttons |
| `motion.ts` | Playing again the fade of an element that stays while what it shows is replaced; the times are variables in `app.css` |
| `ManagerPill.svelte` | What a task's manager is up to, in a row and in the header |
| `ItemNode.svelte` | An item card on the canvas (Svelte Flow) |
| `TimelineTask.svelte`, `TimelineRow.svelte`, `AxisNode.svelte` | The timeline: a task as a box over its dates with its items, the same as shown from afar, and the time axis |
| `layout.ts`, `RouteEdge.svelte` | Placing the items of one task alone, or all tasks on the time axis; placing item cards by dependency depth and routing the edges between them |
| `TaskMenu.svelte`, `ItemMenu.svelte`, `NewTask.svelte` | Changing and adding tasks and items by hand |
| `ArchivedTasks.svelte` | The list of archived tasks, to reopen or delete one |
| `QueueDock.svelte` | The queue, docked at the bottom of the board |
| `chat.svelte.ts`, `Chat.svelte` | Store and panel for the conversation with one manager at a time |
| `ChatBar.svelte`, `ChatIcon.svelte`, `NewChat.svelte` | The list of chats (main manager, task managers, standalone chats) and the mark of each kind; creating a standalone chat, reopening or deleting a closed one |
| `ToolCall.svelte`, `Subagents.svelte`, `SlashMenu.svelte` | A manager's tool calls and approvals, its running subagents, the slash command list |
| `drafts.svelte.ts`, `history.svelte.ts` | Each chat's unsent text and images; recalling sent prompts with the arrow keys |
| `markdown.ts`, `highlight.ts` | Rendering replies: markdown made safe, code highlighted |
| `Terminal.svelte` | A chat's terminal (xterm.js) over a WebSocket |
| `usage.svelte.ts`, `PlanUsage.svelte` | The Claude plan's limits: a block among the board's buttons, which opens a card with a meter per limit |
| `cli.svelte.ts` | The warning shown on the board when the managers' `spool` command is not of spoold's build |
| `Settings.svelte` | The settings page |
| `FolderField.svelte`, `shell.ts` | A folder's path, typed or chosen with the system's dialog through the Electron bridge |
| `coalesce.ts`, `dates.ts`, `focus.ts`, `ConfirmButton.svelte` | Small helpers |

Stores are `*.svelte.ts` files using Svelte 5 runes. The app refetches when
spoold's event stream says something changed; it does not keep its own copy of
the truth.

[`AGENTS.md`](../../AGENTS.md) has the details that matter when changing the
chat or the board, such as how reloads are kept cheap while a manager works.
