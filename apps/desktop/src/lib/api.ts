const BASE_URL = 'http://127.0.0.1:7878'

export type Status = 'todo' | 'in_progress' | 'blocked' | 'done'

export interface Item {
  id: number
  task_id: number | null
  title: string
  status: Status
  queue_pos: number | null
  queue_note: string | null
  depends_on: number[]
  created_at: string
  updated_at: string
}

export async function fetchQueue(): Promise<Item[]> {
  const response = await fetch(`${BASE_URL}/items`)
  if (!response.ok) {
    throw new Error(`spoold returned ${response.status}`)
  }
  return response.json()
}
