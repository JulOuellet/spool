// Client for spoold's HTTP API. Types mirror the spool-api crate.

// Override with VITE_SPOOL_URL to point the app at another spoold.
const BASE_URL: string = import.meta.env.VITE_SPOOL_URL ?? 'http://127.0.0.1:7878'

export type ItemStatus = 'todo' | 'in_progress' | 'blocked' | 'done'
export type TaskStatus = 'open' | 'done' | 'archived'

export interface ItemView {
  id: number
  task_id: number | null
  title: string
  status: ItemStatus
  depends_on: number[]
  created_at: string
  updated_at: string
}

// Who raised a request, and so who is told once it is handled: nobody for the user's own.
export type Raiser =
  | { kind: 'user' }
  | { kind: 'root_manager' }
  | { kind: 'task_manager'; task_id: number }
  | { kind: 'standalone_chat'; chat_id: number }

// Whose chat is meant: null for the main manager, a task's id for its manager, or
// `chat:<id>` for a standalone chat, which belongs to no task.
export type Scope = number | null | `chat:${number}`

export const standaloneScope = (id: number): Scope => `chat:${id}`

// The id of the standalone chat a scope names, if it names one.
export function standaloneId(scope: Scope): number | null {
  return typeof scope === 'string' ? Number(scope.slice('chat:'.length)) : null
}

// A scope as spoold names it in events and statuses: at most one of the two ids is set.
export function scopeOf(taskId: number | null, chatId?: number | null): Scope {
  return chatId == null ? taskId : standaloneScope(chatId)
}

// A chat that belongs to no task: Claude Code in a folder the user chose.
export interface StandaloneView {
  id: number
  name: string
  // The folder its Claude Code runs in.
  dir: string
  created_at: string
  // Set while the chat is closed: kept, but shown in no list of chats and running nothing.
  closed_at: string | null
}

// One entry of the queue: something that is needed from the user.
export interface RequestView {
  id: number
  body: string
  raised_by: Raiser
  // The task it is about, and the item of that task, when there are any.
  task_id: number | null
  item_id: number | null
  position: number
  created_at: string
}

export interface TaskView {
  id: number
  ref: string | null
  title: string
  link: string | null
  status: TaskStatus
  start_date: string
  due_date: string | null
  // The folder the task's work happens in.
  dir: string | null
  // Its place in the user's order of all tasks, archived ones included, counted from 1.
  position: number
  created_at: string
  updated_at: string
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(BASE_URL + path, {
    method,
    headers: body === undefined ? undefined : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!response.ok) throw new Error((await response.text()) || `spoold returned ${response.status}`)
  // Only some answers carry a body.
  const text = await response.text()
  return (text ? JSON.parse(text) : undefined) as T
}

export interface ChatMessage {
  id: number
  // 'tool' is something the manager did; its body is the command. 'peer' is another
  // manager speaking: the main one in a task's chat, a task's one in the main chat.
  // 'queue' is the user speaking through the queue, by handling a request of this manager's.
  // 'subagent' is the end of one of the manager's subagents; its body is what the subagent
  // reported, which may be empty.
  role: 'user' | 'manager' | 'tool' | 'peer' | 'queue' | 'subagent'
  body: string
  // For a peer message, the task whose manager said it; null for the main manager.
  from_task: number | null
  // For a tool message, the tool call itself; null on messages from before these were kept.
  tool: ToolCall | null
  // The images attached to a user message, each shown from `imageUrl`.
  images: number[]
  // For a subagent message, the subagent that ended.
  subagent: SubagentEnd | null
  // For the tool message of a call that started a subagent, that subagent's id.
  started_subagent: string | null
  // Whether this is the first thing the manager said or did in a turn nobody asked for,
  // such as the one Claude Code starts when a subagent in the background has ended.
  starts_turn: boolean
  created_at: string
}

export interface SubagentEnd {
  // The same as the `id` of its `Subagent` while that is listed.
  id: string
  description: string
  // The item it worked on, when spoold could tell and the item still exists.
  item_id: number | null
  // The model it ran on, as on its `Subagent`; null when that was never known.
  model: string | null
  status: 'finished' | 'failed' | 'stopped'
}

// What spoold accepts as an attachment; it checks again.
export const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp']
export const MAX_IMAGES = 6
export const MAX_IMAGE_BYTES = 5 * 1024 * 1024

export function imageUrl(id: number): string {
  return `${BASE_URL}/chat/images/${id}`
}

// A use of one of Claude Code's tools. The input's shape depends on the tool.
export interface ToolCall {
  name: string
  input: Record<string, unknown>
  // What the tool returned; null until it has, and on a call awaiting approval.
  output: string | null
  failed: boolean
}

export interface Approval {
  tool: ToolCall
  // What it would do, in one line.
  summary: string
}

export interface Settings {
  // The folder a task's manager runs in when the task has none of its own.
  default_task_dir: string | null
}

export interface ChatView {
  // The folder the manager runs in.
  dir: string
  messages: ChatMessage[]
  busy: boolean
  draft: string
  approval: Approval | null
  error: string | null
  // The model the manager runs on; null for a manager whose Claude Code never ran.
  model: string | null
  // The reasoning level the manager works at, such as `high`; null while that is unknown
  // and for a model that has no levels.
  effort: string | null
  // How full the conversation's context is; null until Claude Code has counted it, which
  // it does once the manager has replied.
  context: ContextUsage | null
  // The manager's subagents that are running or ended a short while ago, oldest first.
  subagents: Subagent[]
}

// In tokens, as Claude Code last counted them.
export interface ContextUsage {
  tokens: number
  // The size of the window the conversation has to fit in.
  window: number
}

export interface Health {
  status: string
  version: string
  // The commit spoold was built from.
  build: string
  // The `spool` command on the managers' path: of spoold's build, of another one (named
  // when it could say which), or absent.
  cli: { state: 'ok' } | { state: 'mismatch'; found: string | null } | { state: 'missing' }
}

// How much of the user's Claude plan is used, as Claude Code last reported it.
export interface UsageView {
  // Empty until Claude Code has reported, and for an account without plan limits.
  limits: LimitView[]
}

export interface LimitView {
  // Claude Code's name for the limit, such as "five_hour".
  name: string
  // The name to show, such as "Session" or "Week".
  label: string
  // Percent of the limit used; null when not known, as after its reset time has passed.
  used: number | null
  resets_at: string | null
  reached: boolean
  // When Claude Code reported this.
  read_at: string
}

// A subagent the manager started. It is not part of the conversation.
export interface Subagent {
  id: string
  // What it is for, in the manager's words.
  description: string
  // The item of the manager's task it works on, when spoold could tell.
  item_id: number | null
  // The model it runs on, by its full name, once it has replied; before that the name
  // the manager asked for (`haiku`), if it asked for one.
  model: string | null
  status: 'running' | 'finished' | 'failed' | 'stopped'
  started_at: string
  // Null while it runs.
  ended_at: string | null
  // Claude Code's count for it: the size of its latest request to the model (all it has
  // read and written so far) plus the reply, not a sum over its requests. Null until its
  // first reply.
  tokens: number | null
  tool_uses: number
  // Its latest tool calls, oldest first.
  steps: Step[]
  // The last thing it wrote besides using tools, if anything.
  last_message: string | null
}

// One tool call of a subagent.
export interface Step {
  id: string
  tool: ToolCall
  // What it does, in one line.
  summary: string
}

// A slash command of a manager's Claude Code.
export interface CommandView {
  // Without the slash.
  name: string
  description: string
  // What may follow the name, such as `[on|off]`; empty when nothing does.
  argument_hint: string
  // The arguments to pick from, when the hint is nothing but a list of them.
  choices: string[]
}

export interface ModelView {
  // What to ask for: an alias such as `opus`, or a full model name.
  value: string
  name: string
  description: string
  // The full name of the model the value stands for, as `ChatView.model` reports it.
  resolved: string | null
  // The reasoning levels the model can work at, lowest first; none for a model without.
  efforts: string[]
}

export interface CommandsView {
  commands: CommandView[]
  models: ModelView[]
}

export interface ManagerStatus {
  // The task whose manager it is; null for the root manager and for a standalone chat.
  task_id: number | null
  // The standalone chat it is; null for a manager.
  chat_id: number | null
  // Whether it is working on a reply or has a subagent running.
  busy: boolean
  // Whether it is waiting for the user to approve something.
  asking: boolean
  // The items its running subagents work on.
  items: number[]
  // What happened in its chat while the user was not reading it: a turn that finished, or
  // one that failed. Null once spoold was told the chat was seen.
  unread: 'finished' | 'failed' | null
}

// A partial change to a task: what is left out stays as it is, null clears.
export interface TaskEdit {
  title?: string
  ref?: string | null
  link?: string | null
  start_date?: string
  due_date?: string | null
}

export interface NewTask {
  title: string
  ref: string | null
  link: string | null
  start_date: string | null
  due_date: string | null
  dir: string | null
}

// Where the WebSocket of a chat's terminal is, for a terminal of that many columns and rows.
export function terminalUrl(scope: Scope, cols: number, rows: number): string {
  const url = new URL(BASE_URL.replace(/^http/, 'ws') + scoped('/terminal', scope))
  url.searchParams.set('cols', String(cols))
  url.searchParams.set('rows', String(rows))
  return url.toString()
}

// The path with the query that names the chat: none for the main manager.
function scoped(path: string, scope: Scope): string {
  const chat = standaloneId(scope)
  if (chat !== null) return `${path}?chat=${chat}`
  return scope === null ? path : `${path}?task=${scope}`
}

export const api = {
  // The archived ones included.
  tasks: () => request<TaskView[]>('GET', '/tasks?archived=true'),
  items: () => request<ItemView[]>('GET', '/items'),
  createTask: (task: NewTask) => request<TaskView>('POST', '/tasks', task),
  setTaskStatus: (id: number, status: TaskStatus) =>
    request<TaskView>('PUT', `/tasks/${id}/status`, { status }),
  editTask: (id: number, edit: TaskEdit) => request<TaskView>('PATCH', `/tasks/${id}`, edit),
  renameItem: (id: number, title: string) =>
    request<ItemView>('PATCH', `/items/${id}`, { title }),
  setTaskDir: (id: number, dir: string | null) =>
    request<TaskView>('PUT', `/tasks/${id}/dir`, { dir }),
  settings: () => request<Settings>('GET', '/settings'),
  saveSettings: (settings: Settings) => request<Settings>('PUT', '/settings', settings),
  deleteTask: (id: number) => request<void>('DELETE', `/tasks/${id}`),
  // `task` is the id of the task the item belongs to.
  createItem: (title: string, task: number) =>
    request<ItemView>('POST', '/items', { title, task: task.toString() }),
  deleteItem: (id: number) => request<void>('DELETE', `/items/${id}`),
  addDependency: (id: number, depends_on: number) =>
    request<ItemView>('POST', `/items/${id}/dependencies`, { depends_on }),
  removeDependency: (id: number, dependsOn: number) =>
    request<ItemView>('DELETE', `/items/${id}/dependencies/${dependsOn}`),
  setItemStatus: (id: number, status: ItemStatus) =>
    request<ItemView>('PUT', `/items/${id}/status`, { status }),
  queue: () => request<RequestView[]>('GET', '/queue'),
  // Raises a request of the user's own, about an item when one is given.
  ask: (body: string, item?: number) => request<RequestView>('POST', '/queue', { body, item }),
  // `reply` is the user's answer for the manager who raised the request.
  handle: (id: number, reply: string | null) =>
    request<void>('POST', `/queue/${id}/handled`, { reply }),
  moveInQueue: (id: number, position: number) =>
    request<RequestView>('PUT', `/queue/${id}/position`, { position }),
  moveTask: (id: number, position: number) =>
    request<TaskView>('PUT', `/tasks/${id}/position`, { position }),
  setDueDate: (taskId: number, due_date: string | null) =>
    request<TaskView>('PUT', `/tasks/${taskId}/due-date`, { due_date }),
  // The chat calls say whose chat is meant with a `Scope`.
  chat: (scope: Scope) => request<ChatView>('GET', scoped('/chat', scope)),
  chatStatus: () => request<ManagerStatus[]>('GET', '/chat/status'),
  // `images` are image files in base64.
  say: (body: string, images: string[], scope: Scope) =>
    request<void>('POST', scoped('/chat/messages', scope), { body, images }),
  answerApproval: (allow: boolean, scope: Scope) =>
    request<void>('POST', scoped('/chat/approval', scope), { allow }),
  stop: (scope: Scope) => request<void>('POST', scoped('/chat/stop', scope)),
  // Says that the user has the chat in front of them, so nothing in it is unread.
  seen: (scope: Scope) => request<void>('POST', scoped('/chat/seen', scope)),
  newConversation: (scope: Scope) => request<void>('POST', scoped('/chat/conversations', scope)),
  // Starts the chat's Claude Code when it is not running, to ask it.
  commands: (scope: Scope) => request<CommandsView>('GET', scoped('/chat/commands', scope)),
  setModel: (model: string, scope: Scope) =>
    request<void>('POST', scoped('/chat/model', scope), { model }),
  // Without a level, Claude Code goes back to the one it picks for the model.
  setEffort: (effort: string | null, scope: Scope) =>
    request<void>('POST', scoped('/chat/effort', scope), { effort }),
  // The standalone chats, closed ones included.
  chats: () => request<StandaloneView[]>('GET', '/chats'),
  // `model` is the `value` of one of Claude Code's models, or null to let it decide.
  createChat: (dir: string, model: string | null) =>
    request<StandaloneView>('POST', '/chats', { dir, model }),
  renameChat: (id: number, name: string) =>
    request<StandaloneView>('PATCH', `/chats/${id}`, { name }),
  // Closing stops the chat's Claude Code and its terminal, and keeps its conversation.
  setChatClosed: (id: number, closed: boolean) =>
    request<StandaloneView>('PUT', `/chats/${id}/closed`, { closed }),
  deleteChat: (id: number) => request<void>('DELETE', `/chats/${id}`),
  // spoold has Claude Code read it again when what it has is over a minute old.
  usage: () => request<UsageView>('GET', '/usage'),
  health: () => request<Health>('GET', '/health'),
}

export interface StreamHandlers {
  // The stream connected or reconnected: spoold may be another one than before.
  onConnect: () => void
  onBoard: () => void
  // Whose conversation changed.
  onChat: (scope: Scope) => void
  // The next piece of the reply being written in a chat.
  onDelta: (scope: Scope, text: string) => void
  onUsage: () => void
  onDown: () => void
}

// Follows spoold's event stream. `onBoard`, `onChat` and `onUsage` are also called when the stream
// connects or reconnects, since changes may have been missed; the browser reconnects by itself.
export function subscribe(handlers: StreamHandlers): () => void {
  const source = new EventSource(BASE_URL + '/events')
  source.addEventListener('open', () => {
    handlers.onConnect()
    handlers.onBoard()
    handlers.onChat(null)
    handlers.onUsage()
  })
  source.addEventListener('usage_changed', handlers.onUsage)
  source.addEventListener('board_changed', handlers.onBoard)
  source.addEventListener('chat_changed', (event) => {
    const { task_id, chat_id } = JSON.parse(event.data)
    handlers.onChat(scopeOf(task_id, chat_id))
  })
  source.addEventListener('chat_delta', (event) => {
    const { task_id, chat_id, text } = JSON.parse(event.data)
    handlers.onDelta(scopeOf(task_id, chat_id), text)
  })
  source.addEventListener('error', handlers.onDown)
  return () => source.close()
}
