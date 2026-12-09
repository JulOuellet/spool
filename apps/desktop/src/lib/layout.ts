import type { Edge, Node } from '@xyflow/svelte'
import { MarkerType } from '@xyflow/svelte'
import { board, findItem, taskItems, type Item, type Task, type View } from './board.svelte'
import { addDays, daysBetween, startOfWeek, today } from './dates'

export const DAY_WIDTH = 70
export const CARD_WIDTH = 210
export const CARD_HEIGHT = 72
export const AXIS_HEIGHT = 90
const MIN_COLUMN_GAP = 40
const ROW_GAP = 18
const PADDING = 28
const HEADER = 56
// Room for a task's summary, which replaces its cards when zoomed out.
const MIN_TASK_HEIGHT = 270
// Timeline: weeks shown before the first task and after the last due date.
const LEADING_DAYS = 7
const TRAILING_DAYS = 42
const TIMELINE_ROW_GAP = 36
// Map: tasks sit in a grid of equal boxes.
const MAP_COLUMN_GAP = 70
const MAP_TASK_GAP = 60
const MAP_TASKS_PER_ROW = 2
// Boxes stay wide enough for a task's header even when it has few items.
const MAP_MIN_COLUMNS = 3

interface Lane {
  task: Task
  columns: Item[][]
}

interface Box {
  x: number
  y: number
  width: number
  height: number
}

export function timelineStart(): string {
  const earliest = board.tasks.map((task) => task.start).sort()[0] ?? today()
  return startOfWeek(addDays(earliest, -LEADING_DAYS))
}

export function timelineDays(): number {
  const latest = board.tasks.map((task) => task.due).sort().at(-1) ?? today()
  return daysBetween(timelineStart(), latest) + TRAILING_DAYS
}

export function dayToX(day: string): number {
  return daysBetween(timelineStart(), day) * DAY_WIDTH
}

// How many dependency steps separate an item from the start of its task.
function depth(item: Item): number {
  const inTask = item.dependsOn
    .map(findItem)
    .filter((dep): dep is Item => dep !== undefined && dep.taskId === item.taskId)
  return inTask.length === 0 ? 0 : 1 + Math.max(...inTask.map(depth))
}

// Items of a task grouped into columns by dependency depth.
function columnsOf(taskId: string): Item[][] {
  const columns: Item[][] = []
  for (const item of taskItems(taskId)) {
    ;(columns[depth(item)] ??= []).push(item)
  }
  return columns
}

function widthFor(columns: number, gap: number): number {
  // An empty task is drawn as wide as a task with one card.
  const columnCount = Math.max(columns, 1)
  return PADDING * 2 + columnCount * CARD_WIDTH + (columnCount - 1) * gap
}

// A task cannot be drawn narrower than its cards side by side.
export function minTaskWidth(taskId: string): number {
  return widthFor(columnsOf(taskId).length, MIN_COLUMN_GAP)
}

// One task box with its item cards inside, `columnStep` apart.
function laneNodes({ task, columns }: Lane, box: Box, columnStep: number): Node[] {
  return [
    {
      id: task.id,
      type: 'task',
      position: { x: box.x, y: box.y },
      width: box.width,
      height: box.height,
      data: {},
      draggable: false,
      selectable: false,
    },
    ...columns.flatMap((column, columnIndex) =>
      column.map((item, rowIndex) => ({
        id: item.id,
        type: 'item',
        parentId: task.id,
        position: {
          x: PADDING + columnIndex * columnStep,
          y: HEADER + PADDING + rowIndex * (CARD_HEIGHT + ROW_GAP),
        },
        width: CARD_WIDTH,
        height: CARD_HEIGHT,
        data: {},
        selectable: false,
      })),
    ),
  ]
}

// Tasks as rows on a time axis, each running from its start date to its due date.
function timelineNodes(lanes: Lane[], height: number): Node[] {
  const axis: Node = {
    id: 'axis',
    type: 'axis',
    position: { x: 0, y: -AXIS_HEIGHT },
    width: timelineDays() * DAY_WIDTH,
    height: AXIS_HEIGHT + lanes.length * (height + TIMELINE_ROW_GAP),
    data: {},
    draggable: false,
    selectable: false,
    zIndex: -1,
    style: 'pointer-events: none',
  }

  const tasks = lanes.flatMap((lane, index) => {
    const x = dayToX(lane.task.start)
    const width = Math.max(dayToX(lane.task.due) - x, minTaskWidth(lane.task.id))
    const y = index * (height + TIMELINE_ROW_GAP)
    // Columns spread over the whole bar, so cards read left to right across its time span.
    const count = lane.columns.length
    const columnStep = count > 1 ? (width - PADDING * 2 - CARD_WIDTH) / (count - 1) : 0
    return laneNodes(lane, { x, y, width, height }, columnStep)
  })

  return [axis, ...tasks]
}

function mapNodes(lanes: Lane[], height: number): Node[] {
  const maxColumns = Math.max(MAP_MIN_COLUMNS, ...lanes.map((lane) => lane.columns.length))
  const width = widthFor(maxColumns, MAP_COLUMN_GAP)

  return lanes.flatMap((lane, index) => {
    const x = (index % MAP_TASKS_PER_ROW) * (width + MAP_TASK_GAP)
    const y = Math.floor(index / MAP_TASKS_PER_ROW) * (height + MAP_TASK_GAP)
    return laneNodes(lane, { x, y, width, height }, CARD_WIDTH + MAP_COLUMN_GAP)
  })
}

export function buildNodes(view: View): Node[] {
  const lanes = board.tasks.map((task) => ({ task, columns: columnsOf(task.id) }))
  const maxRows = Math.max(
    1,
    ...lanes.flatMap((lane) => lane.columns.map((column) => column.length)),
  )
  const height = Math.max(
    MIN_TASK_HEIGHT,
    HEADER + PADDING * 2 + maxRows * CARD_HEIGHT + (maxRows - 1) * ROW_GAP,
  )

  return view === 'timeline' ? timelineNodes(lanes, height) : mapNodes(lanes, height)
}

export function buildEdges(): Edge[] {
  return board.items.flatMap((item) =>
    item.dependsOn.map((depId) => ({
      id: `${depId}-${item.id}`,
      source: depId,
      target: item.id,
      selectable: false,
      class: findItem(depId)?.status === 'done' ? 'satisfied' : '',
      markerEnd: { type: MarkerType.ArrowClosed, width: 18, height: 18 },
    })),
  )
}
