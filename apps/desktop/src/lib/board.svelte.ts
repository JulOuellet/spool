// The board as the app sees it: spoold's tasks and items, kept current through its event stream.

import {
  api,
  subscribe,
  type ItemStatus,
  type ItemView,
  type NewTask,
  type Raiser,
  type RequestView,
  type Settings,
  type TaskEdit,
  type TaskView,
} from './api'
import { appendDraft, chat, refreshChat, setChats, setTaskChats, statusOf } from './chat.svelte'
import { standaloneScope } from './api'
import { keepDrafts } from './drafts.svelte'
import { coalesced } from './coalesce'
import { addDays, daysBetween, describeDue, formatDay, today } from './dates'
import { followCli, refreshCli } from './cli.svelte'
import { followUsage, refreshUsage } from './usage.svelte'

export type Status = ItemStatus

// Ids are prefixed strings ("t3", "i12", "r7") because the canvas needs one id space for all
// nodes.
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
  // Its place in the user's order of all tasks, archived ones included, counted from 1.
  position: number
}

// A task that was taken off the board, with what is left to say of its items.
export interface ArchivedTask extends Task {
  itemCount: number
  doneCount: number
}

export interface Item {
  id: string
  taskId: string | null
  title: string
  status: Status
  dependsOn: string[]
}

// One entry of the queue: something a manager, or the user, needs from the user.
export interface Request {
  id: string
  text: string
  // Who is told once it is handled: nobody for the user's own.
  raisedBy: Raiser
  // What it is about, when it is about a task or one of its items.
  taskId: string | null
  itemId: string | null
}

const TASK_COLORS = 6
// How long the bar of a task without a due date is drawn.
const OPEN_ENDED_DAYS = 14

export const board = $state({
  // In the user's order.
  tasks: [] as Task[],
  // Last archived first.
  archived: [] as ArchivedTask[],
  items: [] as Item[],
  // First to last.
  queue: [] as Request[],
  settings: { default_task_dir: null } as Settings,
  loaded: false,
  error: null as string | null,
})

// How all the tasks are shown: as a list of rows, or on a time axis.
export type View = 'list' | 'timeline'

export const ui = $state({
  view: 'list' as View,
  // List: the task whose items are shown on the canvas, in place of the list.
  opened: null as string | null,
  // Timeline: whether tasks are shown as summaries, without their items.
  far: false,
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
  archivedOpen: false,
  // Bumped when node positions must be recomputed from the board.
  layoutVersion: 0,
})

const taskId = (id: number) => `t${id}`
export const itemId = (id: number) => `i${id}`
const requestId = (id: number) => `r${id}`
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
    position: task.position,
  }
}

function toItem(item: ItemView): Item {
  return {
    id: itemId(item.id),
    taskId: item.task_id === null ? null : taskId(item.task_id),
    title: item.title,
    status: item.status,
    dependsOn: item.depends_on.map(itemId),
  }
}

function toRequest(request: RequestView): Request {
  return {
    id: requestId(request.id),
    text: request.body,
    raisedBy: request.raised_by,
    taskId: request.task_id === null ? null : taskId(request.task_id),
    itemId: request.item_id === null ? null : itemId(request.item_id),
  }
}

// What spoold last answered, to tell a reload that changed nothing from one that did.
let lastLoaded = ''

// Agents change the board in bursts, so the reloads are coalesced.
const refresh = coalesced(async () => {
  try {
    const [tasks, items, queue, settings, chats] = await Promise.all([
      api.tasks(),
      api.items(),
      api.queue(),
      api.settings(),
      api.chats(),
    ])
    board.error = null
    const loaded = JSON.stringify([tasks, items, queue, settings, chats])
    if (loaded === lastLoaded) return
    lastLoaded = loaded
    board.settings = settings
    const open = tasks.filter((task) => task.status !== 'archived')
    board.tasks = open.map(toTask)
    if (!findTask(ui.opened)) ui.opened = null
    // Items of archived tasks are not shown, only counted.
    board.items = items
      .filter((item) => open.some((task) => task.id === item.task_id))
      .map(toItem)
    board.archived = tasks
      .filter((task) => task.status === 'archived')
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at) || b.id - a.id)
      .map((task) => {
        const own = items.filter((item) => item.task_id === task.id)
        return {
          ...toTask(task),
          itemCount: own.length,
          doneCount: own.filter((item) => item.status === 'done').length,
        }
      })
    board.queue = queue.map(toRequest)
    board.loaded = true
    setChats(chats)
    setTaskChats(open.map((task) => task.id))
    keepDrafts([...open.map((task) => task.id), ...chats.map((chat) => standaloneScope(chat.id))])
    ui.layoutVersion++
  } catch {
    board.error = 'Cannot reach spoold. Is it running?'
  }
})

// Starts following spoold. Returns a function that stops.
export function connect(): () => void {
  refresh()
  refreshChat(chat.scope)
  refreshUsage()
  const unfollowUsage = followUsage()
  refreshCli()
  const unfollowCli = followCli()
  const unsubscribe = subscribe({
    onConnect: refreshCli,
    onBoard: refresh,
    onChat: refreshChat,
    onDelta: appendDraft,
    onUsage: refreshUsage,
    onDown: () => (board.error = 'Lost the connection to spoold. Retrying…'),
  })
  return () => {
    unsubscribe()
    unfollowUsage()
    unfollowCli()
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
// The name under which the form of the add button is the board's open menu.
export const ADD_MENU = 'new-task'

export function toggleMenu(id: string, anchor: Element) {
  const open = ui.selected === id
  ui.selected = open ? null : id
  ui.menuAnchor = open ? null : anchor.getBoundingClientRect()
}

// A path with the home folder written as ~, which keeps the telling end of it in view.
export const shortDir = (dir: string) => dir.replace(/^\/(home|Users)\/[^/]+/, '~')

// The end of a folder's path, which is what tells folders apart, for where room is scarce.
export function briefDir(dir: string): string {
  const parts = shortDir(dir).split('/')
  return parts.length > 3 ? `…/${parts.slice(-2).join('/')}` : parts.join('/')
}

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

// How pressing a task's due date is: past, within three days, or neither.
export function urgency(task: Task): '' | 'soon' | 'overdue' {
  if (task.done || !task.hasDue) return ''
  const daysLeft = daysBetween(today(), task.due)
  return daysLeft < 0 ? 'overdue' : daysLeft <= 3 ? 'soon' : ''
}

// A task's due date in few words: one that is near or past says how near, one that is far
// off is only named. Nothing for a task without one.
export function dueOf(task: Task): { kind: '' | 'soon' | 'overdue'; text: string } | null {
  if (task.done) return { kind: '', text: 'done' }
  if (!task.hasDue) return null
  const kind = urgency(task)
  return { kind, text: kind ? describeDue(task.due) : formatDay(task.due) }
}

export type ManagerState = 'asking' | 'working' | 'failed' | 'unread'

export const MANAGER_STATES: Record<ManagerState, { label: string; title: string }> = {
  asking: { label: 'needs you', title: 'Its manager is waiting for your answer' },
  working: { label: 'working', title: 'Its manager is working' },
  failed: { label: 'failed', title: 'Its manager ran into an error; open its chat to read' },
  unread: { label: 'unread', title: 'Its manager finished; open its chat to read' },
}

// What a task's manager is up to or left unread, the most pressing first.
export function managerState(id: string): ManagerState | null {
  const manager = statusOf(numeric(id))
  if (manager?.asking) return 'asking'
  if (manager?.busy) return 'working'
  if (manager?.unread === 'failed') return 'failed'
  return manager?.unread ? 'unread' : null
}

// The group of a task in the list, the one that most needs the user first: its manager
// waits for the user or failed, left something unread, is working; then the other open
// tasks, and the done ones. It follows from the task's state, so it is never chosen by hand.
export function attention(task: Task): number {
  const state = managerState(task.id)
  if (state === 'asking' || state === 'failed') return 0
  if (state === 'unread') return 1
  if (state === 'working') return 2
  return task.done ? 4 : 3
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
  const index = board.queue.findIndex((request) => request.id === id)
  return index === -1 ? null : index + 1
}

// The open requests about an item, in the order of the queue.
export function itemRequests(id: string): Request[] {
  return board.queue.filter((request) => request.itemId === id)
}

// The task whose manager raised a request, if one did. An archived task's manager still can.
export function raiserTask(request: Request): Task | undefined {
  const { raisedBy } = request
  if (raisedBy.kind !== 'task_manager') return undefined
  const id = taskId(raisedBy.task_id)
  return findTask(id) ?? board.archived.find((task) => task.id === id)
}

// Puts a request of the user's own about an item in the queue, unless the item has one.
export function askAbout(id: string) {
  const item = findItem(id)
  if (!item || item.status === 'done' || itemRequests(id).length > 0) return
  send(api.ask(item.title, numeric(id)))
}

// Puts a request of the user's own in the queue: a note of something to do.
export function ask(text: string) {
  send(api.ask(text))
}

// Takes a request out of the queue once it has been dealt with. The manager who raised
// it is told, with the reply if there is one.
export function markHandled(id: string, reply: string) {
  send(api.handle(numeric(id), reply.trim() || null))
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

// Back on the board as an open task, whatever it was before.
export function reopenTask(id: string) {
  send(api.setTaskStatus(numeric(id), 'open'))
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
  const fromIndex = board.queue.findIndex((request) => request.id === id)
  if (fromIndex === -1 || fromIndex === toIndex) return
  const [request] = board.queue.splice(fromIndex, 1)
  board.queue.splice(toIndex, 0, request)
}

export function saveQueuePosition(id: string) {
  const position = queuePosition(id)
  if (position !== null) send(api.moveInQueue(numeric(id), position))
}

// Puts a task where another one is in the user's order.
export function moveTask(id: string, onto: string) {
  const from = board.tasks.findIndex((task) => task.id === id)
  const to = board.tasks.findIndex((task) => task.id === onto)
  if (from === -1 || to === -1 || from === to) return
  const [task] = board.tasks.splice(from, 1)
  board.tasks.splice(to, 0, task)
}

// spoold counts a task's position among all tasks, and the board does not show the
// archived ones: the moved task is given the place right before the task that now follows
// it here, or right after the one before it.
export function saveTaskPosition(id: string) {
  const index = board.tasks.findIndex((task) => task.id === id)
  const task = board.tasks[index]
  const after = board.tasks[index + 1]
  const before = board.tasks[index - 1]
  if (!task || !(after ?? before)) return
  // The places are counted without the moved task, which closes the gap it leaves.
  const without = (other: Task) => other.position - (other.position > task.position ? 1 : 0)
  send(api.moveTask(numeric(id), after ? without(after) : without(before) + 1))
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
