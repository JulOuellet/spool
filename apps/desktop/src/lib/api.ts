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
  queue_pos: number | null
  queue_note: string | null
  depends_on: number[]
  created_at: string
  updated_at: string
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
  // 'tool' is something the manager did; its body is the command.
  role: 'user' | 'manager' | 'tool'
  body: string
  created_at: string
}

export interface Approval {
  tool: string
  summary: string
}

export interface ChatView {
  messages: ChatMessage[]
  busy: boolean
  draft: string
  approval: Approval | null
  error: string | null
}

export interface NewTask {
  title: string
  ref: string | null
  link: string | null
  start_date: string | null
  due_date: string | null
  dir: string | null
}

export const api = {
  tasks: () => request<TaskView[]>('GET', '/tasks'),
  items: () => request<ItemView[]>('GET', '/items'),
  createTask: (task: NewTask) => request<TaskView>('POST', '/tasks', task),
  setTaskStatus: (id: number, status: TaskStatus) =>
    request<TaskView>('PUT', `/tasks/${id}/status`, { status }),
  deleteTask: (id: number) => request<void>('DELETE', `/tasks/${id}`),
  // `task` is the id of the task the item belongs to; without one the item is a one-off.
  createItem: (title: string, task?: number) =>
    request<ItemView>('POST', '/items', { title, task: task?.toString() }),
  deleteItem: (id: number) => request<void>('DELETE', `/items/${id}`),
  addDependency: (id: number, depends_on: number) =>
    request<ItemView>('POST', `/items/${id}/dependencies`, { depends_on }),
  removeDependency: (id: number, dependsOn: number) =>
    request<ItemView>('DELETE', `/items/${id}/dependencies/${dependsOn}`),
  setItemStatus: (id: number, status: ItemStatus) =>
    request<ItemView>('PUT', `/items/${id}/status`, { status }),
  enqueue: (id: number) => request<ItemView>('PUT', `/queue/${id}`, {}),
  unqueue: (id: number) => request<ItemView>('DELETE', `/queue/${id}`),
  moveInQueue: (id: number, position: number) =>
    request<ItemView>('PUT', `/queue/${id}/position`, { position }),
  setDueDate: (taskId: number, due_date: string | null) =>
    request<TaskView>('PUT', `/tasks/${taskId}/due-date`, { due_date }),
  chat: () => request<ChatView>('GET', '/chat'),
  say: (body: string) => request<void>('POST', '/chat/messages', { body }),
  answerApproval: (allow: boolean) => request<void>('POST', '/chat/approval', { allow }),
  newConversation: () => request<void>('POST', '/chat/conversations'),
}

export interface StreamHandlers {
  onBoard: () => void
  // `taskId` says whose conversation it is: a task's manager, or the root manager for null.
  onChat: (taskId: number | null) => void
  // The next piece of the reply a manager is writing.
  onDelta: (taskId: number | null, text: string) => void
  onDown: () => void
}

// Follows spoold's event stream. `onBoard` and `onChat` are also called when the stream
// connects or reconnects, since changes may have been missed; the browser reconnects by itself.
export function subscribe(handlers: StreamHandlers): () => void {
  const source = new EventSource(BASE_URL + '/events')
  source.addEventListener('open', () => {
    handlers.onBoard()
    handlers.onChat(null)
  })
  source.addEventListener('board_changed', handlers.onBoard)
  source.addEventListener('chat_changed', (event) => handlers.onChat(JSON.parse(event.data).task_id))
  source.addEventListener('chat_delta', (event) => {
    const { task_id, text } = JSON.parse(event.data)
    handlers.onDelta(task_id, text)
  })
  source.addEventListener('error', handlers.onDown)
  return () => source.close()
}
