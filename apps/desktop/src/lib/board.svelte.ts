// Prototype state: made-up data held in memory, no backend.

import { addDays, today } from './dates'

export type Status = 'todo' | 'in_progress' | 'done'

export interface Task {
  id: string
  key: string
  title: string
  // Index into the --task-N colours in app.css.
  color: number
  start: string
  due: string
}

function fromToday(days: number): string {
  return addDays(today(), days)
}

export interface Item {
  id: string
  taskId: string | null
  title: string
  status: Status
  dependsOn: string[]
}

export const board = $state({
  tasks: [
    { id: 't1', key: 'DATA-123', title: 'Customer export pipeline', color: 1, start: fromToday(-8), due: fromToday(13) },
    { id: 't2', key: 'DATA-140', title: 'Billing reconciliation', color: 2, start: fromToday(-3), due: fromToday(9) },
    { id: 't3', key: 'PLAT-77', title: 'Notebook migration', color: 3, start: fromToday(-10), due: fromToday(4) },
    { id: 't4', key: 'DATA-151', title: 'Churn dashboard refresh', color: 4, start: fromToday(-12), due: fromToday(6) },
    { id: 't5', key: 'PLAT-82', title: 'Warehouse cost review', color: 5, start: fromToday(3), due: fromToday(17) },
    { id: 't6', key: 'DATA-160', title: 'Partner feed onboarding', color: 6, start: fromToday(-5), due: fromToday(20) },
  ] as Task[],
  items: [
    { id: 'i1', taskId: 't1', title: 'Design export schema', status: 'done', dependsOn: [] },
    { id: 'i2', taskId: 't1', title: 'Implement extractor', status: 'in_progress', dependsOn: ['i1'] },
    { id: 'i3', taskId: 't1', title: 'Write Databricks notebook', status: 'todo', dependsOn: ['i1'] },
    { id: 'i4', taskId: 't1', title: 'Open PR', status: 'todo', dependsOn: ['i2', 'i3'] },
    { id: 'i5', taskId: 't1', title: 'Address review comments', status: 'todo', dependsOn: ['i4'] },
    { id: 'i6', taskId: 't1', title: 'QA on staging', status: 'todo', dependsOn: ['i5'] },

    { id: 'i7', taskId: 't2', title: 'Reproduce the mismatch', status: 'done', dependsOn: [] },
    { id: 'i8', taskId: 't2', title: 'Fix rounding in invoice job', status: 'todo', dependsOn: ['i7'] },
    { id: 'i9', taskId: 't2', title: 'Backfill October invoices', status: 'todo', dependsOn: ['i8'] },
    { id: 'i10', taskId: 't2', title: 'Reply on ticket with findings', status: 'todo', dependsOn: ['i8'] },

    { id: 'i11', taskId: 't3', title: 'Inventory legacy notebooks', status: 'done', dependsOn: [] },
    { id: 'i12', taskId: 't3', title: 'Migrate ingestion notebooks', status: 'todo', dependsOn: ['i11'] },
    { id: 'i13', taskId: 't3', title: 'Migrate reporting notebooks', status: 'todo', dependsOn: ['i11'] },
    { id: 'i14', taskId: 't3', title: 'Review PR #1234', status: 'todo', dependsOn: [] },
    { id: 'i15', taskId: 't3', title: 'Decommission old cluster', status: 'todo', dependsOn: ['i12', 'i13'] },

    { id: 'i20', taskId: 't4', title: 'Agree metric definitions', status: 'done', dependsOn: [] },
    { id: 'i21', taskId: 't4', title: 'Rebuild churn model query', status: 'done', dependsOn: ['i20'] },
    { id: 'i22', taskId: 't4', title: 'Update dashboard tiles', status: 'todo', dependsOn: ['i21'] },
    { id: 'i23', taskId: 't4', title: 'Validate numbers with finance', status: 'todo', dependsOn: ['i21'] },
    { id: 'i24', taskId: 't4', title: 'Announce the new dashboard', status: 'todo', dependsOn: ['i22', 'i23'] },

    { id: 'i30', taskId: 't5', title: 'Pull last quarter usage', status: 'todo', dependsOn: [] },
    { id: 'i31', taskId: 't5', title: 'Find the ten costliest jobs', status: 'todo', dependsOn: ['i30'] },
    { id: 'i32', taskId: 't5', title: 'Propose cluster right-sizing', status: 'todo', dependsOn: ['i31'] },

    { id: 'i40', taskId: 't6', title: 'Read partner feed spec', status: 'done', dependsOn: [] },
    { id: 'i41', taskId: 't6', title: 'Request sandbox credentials', status: 'done', dependsOn: [] },
    { id: 'i42', taskId: 't6', title: 'Build ingestion job', status: 'todo', dependsOn: ['i40', 'i41'] },
    { id: 'i43', taskId: 't6', title: 'Map fields to our schema', status: 'todo', dependsOn: ['i40'] },
    { id: 'i44', taskId: 't6', title: 'Run end-to-end test', status: 'todo', dependsOn: ['i42', 'i43'] },
    { id: 'i45', taskId: 't6', title: 'Hand over to support', status: 'todo', dependsOn: ['i44'] },

    { id: 'i16', taskId: null, title: 'Answer Sam about the export format', status: 'todo', dependsOn: [] },
  ] as Item[],
  // Item ids in processing order; the first is the one to work on now.
  queue: ['i2', 'i8', 'i16', 'i22'],
})

// Timeline: tasks on a fixed time axis. Map: tasks on a canvas that pans and zooms freely.
export type View = 'timeline' | 'map'

export const ui = $state({
  view: 'timeline' as View,
  highlighted: null as string | null,
  draggingOverDock: false,
  // Bumped when node positions must be recomputed from the board.
  layoutVersion: 0,
})

let nextId = 100

export function findItem(id: string): Item | undefined {
  return board.items.find((item) => item.id === id)
}

export function findTask(id: string | null): Task | undefined {
  return board.tasks.find((task) => task.id === id)
}

export function taskColor(taskId: string | null): string {
  const task = findTask(taskId)
  return task ? `var(--task-${task.color})` : 'var(--muted)'
}

export function setDue(taskId: string, due: string) {
  const task = findTask(taskId)
  if (task) task.due = due
}

export function taskItems(taskId: string): Item[] {
  return board.items.filter((item) => item.taskId === taskId)
}

export function openDependencies(item: Item): Item[] {
  return item.dependsOn
    .map(findItem)
    .filter((dep): dep is Item => dep !== undefined && dep.status !== 'done')
}

// The item being worked on in a task, or else the first one that can be started.
export function nextItem(taskId: string): Item | undefined {
  const items = taskItems(taskId)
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
  board.queue.push(id)
}

export function dequeue(id: string) {
  const item = findItem(id)
  if (item?.status === 'in_progress') item.status = 'todo'
  board.queue = board.queue.filter((queued) => queued !== id)
}

export function moveInQueue(id: string, toIndex: number) {
  const fromIndex = board.queue.indexOf(id)
  if (fromIndex === -1 || fromIndex === toIndex) return
  board.queue.splice(fromIndex, 1)
  board.queue.splice(toIndex, 0, id)
}

export function start(id: string) {
  for (const item of board.items) {
    if (item.status === 'in_progress') item.status = 'todo'
  }
  const item = findItem(id)
  if (!item) return
  item.status = 'in_progress'
  board.queue = [id, ...board.queue.filter((queued) => queued !== id)]
}

export function complete(id: string) {
  const item = findItem(id)
  if (!item) return
  item.status = 'done'
  board.queue = board.queue.filter((queued) => queued !== id)
}

export function addOrphan(title: string) {
  const id = `i${nextId++}`
  board.items.push({ id, taskId: null, title, status: 'todo', dependsOn: [] })
  board.queue.push(id)
}
