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
  return response.status === 204 ? (undefined as T) : response.json()
}

export const api = {
  tasks: () => request<TaskView[]>('GET', '/tasks'),
  items: () => request<ItemView[]>('GET', '/items'),
  createItem: (title: string) => request<ItemView>('POST', '/items', { title }),
  setItemStatus: (id: number, status: ItemStatus) =>
    request<ItemView>('PUT', `/items/${id}/status`, { status }),
  enqueue: (id: number) => request<ItemView>('PUT', `/queue/${id}`, {}),
  unqueue: (id: number) => request<ItemView>('DELETE', `/queue/${id}`),
  moveInQueue: (id: number, position: number) =>
    request<ItemView>('PUT', `/queue/${id}/position`, { position }),
  setDueDate: (taskId: number, due_date: string | null) =>
    request<TaskView>('PUT', `/tasks/${taskId}/due-date`, { due_date }),
}

// Calls `onChange` when the stream connects (or reconnects) and whenever spoold reports a
// change, and `onDown` when the connection is lost. The browser reconnects by itself.
export function subscribe(onChange: () => void, onDown: () => void): () => void {
  const source = new EventSource(BASE_URL + '/events')
  source.addEventListener('open', onChange)
  source.addEventListener('board_changed', onChange)
  source.addEventListener('error', onDown)
  return () => source.close()
}
