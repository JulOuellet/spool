// The board as the app sees it: spoold's tasks and items, kept current through its event stream.

import {
  api,
  subscribe,
  type ItemStatus,
  type ItemView,
  type NewTask,
  type Settings,
  type TaskEdit,
  type TaskView,
} from './api'
import { appendDraft, chat, refreshChat } from './chat.svelte'
import { keepDrafts } from './drafts.svelte'
import { coalesced } from './coalesce'
import { addDays, today } from './dates'
import { followUsage, refreshUsage } from './usage.svelte'

export type Status = ItemStatus

// Ids are prefixed strings ("t3", "i12") because the canvas needs one id space for all nodes.
export interface Task {
  id: string
  // The ref, or "#id" for a task without one.
  key: string
  ref: string | null
  link: string | null
  title: string
  // Index into the --task-N colours in app.css.
  color: number
  start: string
  // Where the task's bar ends: the due date, or a stand-in when it has none.
  due: string
  hasDue: boolean
  done: boolean
  // The folder of its own the task's work happens in, if it has one.
  dir: string | null
}

export interface Item {
  id: string
  taskId: string | null
  title: string
  status: Status
  dependsOn: string[]
  // Why the item is in the queue, if a reason was given.
  note: string | null
}

const TASK_COLORS = 6
// How long the bar of a task without a due date is drawn.
const OPEN_ENDED_DAYS = 14

export const board = $state({
  tasks: [] as Task[],
  items: [] as Item[],
  // Ids of the queued items, first to last.
  queue: [] as string[],
  settings: { default_task_dir: null } as Settings,
  loaded: false,
  error: null as string | null,
})

// Timeline: tasks on a fixed time axis. Map: tasks on a canvas that pans and zooms freely.
export type View = 'timeline' | 'map'

export const ui = $state({
  view: 'map' as View,
  highlighted: null as string | null,
  // An item the board is asked to move to from elsewhere, until it has.
  reveal: null as string | null,
  // The id of the task or item whose menu is open, or the name of another open menu.
  selected: null as string | null,
  // The item card under the pointer.
  hovered: null as string | null,
  // The part of the window that menu belongs to.
  menuAnchor: null as DOMRect | null,
  draggingOverDock: false,
  settingsOpen: false,
  // Bumped when node positions must be recomputed from the board.
  layoutVersion: 0,
})

const taskId = (id: number) => `t${id}`
export const itemId = (id: number) => `i${id}`
export const numeric = (id: string) => Number(id.slice(1))

function toTask(task: TaskView): Task {
  const from = task.start_date > today() ? task.start_date : today()
  return {
    id: taskId(task.id),
    key: task.ref ?? `#${task.id}`,
    ref: task.ref,
    link: task.link,
    title: task.title,
    color: ((task.id - 1) % TASK_COLORS) + 1,
    start: task.start_date,
    due: task.due_date ?? addDays(from, OPEN_ENDED_DAYS),
    hasDue: task.due_date !== null,
    done: task.status === 'done',
    dir: task.dir,
  }
}

function toItem(item: ItemView): Item {
  return {
    id: itemId(item.id),
    taskId: item.task_id === null ? null : taskId(item.task_id),
    title: item.title,
    status: item.status,
    dependsOn: item.depends_on.map(itemId),
    note: item.queue_note,
  }
}

// What spoold last answered, to tell a reload that changed nothing from one that did.
let lastLoaded = ''

// Agents change the board in bursts, so the reloads are coalesced.
const refresh = coalesced(async () => {
  try {
    const [tasks, items, settings] = await Promise.all([api.tasks(), api.items(), api.settings()])
    board.error = null
    const loaded = JSON.stringify([tasks, items, settings])
    if (loaded === lastLoaded) return
    lastLoaded = loaded
    board.settings = settings
    board.tasks = tasks.map(toTask)
    // Items of archived tasks are not shown.
    board.items = items
      .filter((item) => item.task_id === null || tasks.some((task) => task.id === item.task_id))
      .map(toItem)
    board.queue = items
      .filter((item) => item.queue_pos !== null)
      .sort((a, b) => a.queue_pos! - b.queue_pos!)
      .map((item) => itemId(item.id))
      .filter((id) => board.items.some((item) => item.id === id))
    board.loaded = true
    keepDrafts(tasks.map((task) => task.id))
    ui.layoutVersion++
  } catch {
    board.error = 'Cannot reach spoold. Is it running?'
  }
})

// Starts following spoold. Returns a function that stops.
export function connect(): () => void {
  refresh()
  refreshChat(chat.task)
  refreshUsage()
  const unfollowUsage = followUsage()
  const unsubscribe = subscribe({
    onBoard: refresh,
    onChat: refreshChat,
    onDelta: appendDraft,
    onUsage: refreshUsage,
    onDown: () => (board.error = 'Lost the connection to spoold. Retrying…'),
  })
  return () => {
    unsubscribe()
    unfollowUsage()
  }
}

// How long a refused change stays on screen.
const REFUSAL_MS = 5000

// Sends a change to spoold. Its event stream then brings the new state back; on failure the
// board is reloaded so that it never shows something spoold refused.
async function send(change: Promise<unknown>) {
  try {
    await change
  } catch (error) {
    // Reloaded even if spoold's answer is the same: the screen may be ahead of it.
    lastLoaded = ''
    await refresh()
    const message = error instanceof Error ? error.message : String(error)
    board.error = message
    setTimeout(() => board.error === message && (board.error = null), REFUSAL_MS)
  }
}

// Opens the menu of a task or item next to `anchor`, or closes it if it was open.
export function toggleMenu(id: string, anchor: Element) {
  const open = ui.selected === id
  ui.selected = open ? null : id
  ui.menuAnchor = open ? null : anchor.getBoundingClientRect()
}

// A path with the home folder written as ~, which keeps the telling end of it in view.
export const shortDir = (dir: string) => dir.replace(/^\/(home|Users)\/[^/]+/, '~')

// The folder a task's manager runs in, as far as the board knows it, for display.
export function taskDir(task: Task): string {
  if (task.dir) return shortDir(task.dir)
  const fallback = board.settings.default_task_dir
  return fallback ? `${shortDir(fallback)} (default)` : 'no folder'
}

export function closeMenu() {
  ui.selected = null
  ui.menuAnchor = null
}

export function findItem(id: string): Item | undefined {
  return board.items.find((item) => item.id === id)
}

export function findTask(id: string | null): Task | undefined {
  return board.tasks.find((task) => task.id === id)
}

export function taskColor(id: string | null): string {
  const task = findTask(id)
  return task ? `var(--task-${task.color})` : 'var(--muted)'
}

export function taskItems(id: string): Item[] {
  return board.items.filter((item) => item.taskId === id)
}

// The item whose dependencies are brought out: the one under the pointer, else the one
// whose menu is open.
function inFocus(): Item | undefined {
  return findItem(ui.hovered ?? ui.selected ?? '')
}

// How much a dependency between two items stands out while an item of their task is in
// focus: 'lit' if it is one of the two, 'dim' if not, and '' when none is in focus.
export function emphasis(from: string, to: string): '' | 'lit' | 'dim' {
  const focus = inFocus()
  if (!focus || focus.taskId !== findItem(from)?.taskId) return ''
  return focus.id === from || focus.id === to ? 'lit' : 'dim'
}

// Whether an item is the one in focus, depends on it or is depended on by it. Items of
// other tasks are left alone.
export function nearFocus(item: Item): boolean {
  const focus = inFocus()
  return (
    !focus ||
    focus.taskId !== item.taskId ||
    focus.id === item.id ||
    focus.dependsOn.includes(item.id) ||
    item.dependsOn.includes(focus.id)
  )
}

export function openDependencies(item: Item): Item[] {
  return item.dependsOn
    .map(findItem)
    .filter((dep): dep is Item => dep !== undefined && dep.status !== 'done')
}

// The item being worked on in a task, or else the first one that can be started.
export function nextItem(id: string): Item | undefined {
  const items = taskItems(id)
  return (
    items.find((item) => item.status === 'in_progress') ??
    items.find((item) => item.status === 'todo' && openDependencies(item).length === 0)
  )
}

export function queuePosition(id: string): number | null {
  const index = board.queue.indexOf(id)
  return index === -1 ? null : index + 1
}

export function enqueue(id: string) {
  const item = findItem(id)
  if (!item || item.status === 'done' || board.queue.includes(id)) return
  send(api.enqueue(numeric(id)))
}

// Takes an item out of the queue once it has been dealt with; its status is untouched.
export function markHandled(id: string) {
  send(api.unqueue(numeric(id)))
}

export function complete(id: string) {
  send(api.setItemStatus(numeric(id), 'done'))
}

export function addOneOff(title: string) {
  send(api.createItem(title))
}

export function addTask(task: NewTask) {
  send(api.createTask(task))
}

export function addItem(taskId: string, title: string) {
  send(api.createItem(title, numeric(taskId)))
}

export function setStatus(id: string, status: Status) {
  send(api.setItemStatus(numeric(id), status))
}

export function removeItem(id: string) {
  send(api.deleteItem(numeric(id)))
}

export function editTask(id: string, edit: TaskEdit) {
  send(api.editTask(numeric(id), edit))
}

export function renameItem(id: string, title: string) {
  send(api.renameItem(numeric(id), title))
}

export function setTaskDir(id: string, dir: string | null) {
  send(api.setTaskDir(numeric(id), dir))
}

export function saveSettings(settings: Settings) {
  send(api.saveSettings(settings))
}

export function setTaskDone(id: string, done: boolean) {
  send(api.setTaskStatus(numeric(id), done ? 'done' : 'open'))
}

// Archived tasks leave the board but stay in spoold.
export function archiveTask(id: string) {
  send(api.setTaskStatus(numeric(id), 'archived'))
}

// Deletes the task and its items for good.
export function removeTask(id: string) {
  send(api.deleteTask(numeric(id)))
}

export function addDependency(id: string, dependsOn: string) {
  send(api.addDependency(numeric(id), numeric(dependsOn)))
}

export function removeDependency(id: string, dependsOn: string) {
  send(api.removeDependency(numeric(id), numeric(dependsOn)))
}

// Reordering and due dates change on screen while dragging and are saved when the drag ends.

export function moveInQueue(id: string, toIndex: number) {
  const fromIndex = board.queue.indexOf(id)
  if (fromIndex === -1 || fromIndex === toIndex) return
  board.queue.splice(fromIndex, 1)
  board.queue.splice(toIndex, 0, id)
}

export function saveQueuePosition(id: string) {
  const position = queuePosition(id)
  if (position !== null) send(api.moveInQueue(numeric(id), position))
}

export function setDue(id: string, due: string) {
  const task = findTask(id)
  if (!task) return
  task.due = due
  task.hasDue = true
}

export function saveDue(id: string) {
  const task = findTask(id)
  if (task) send(api.setDueDate(numeric(id), task.due))
}
