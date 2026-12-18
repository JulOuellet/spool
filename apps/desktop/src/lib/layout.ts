import type { Edge, Node } from '@xyflow/svelte'
import { board, findItem, taskItems, type Item, type Task, type View } from './board.svelte'
import { addDays, daysBetween, startOfWeek, today } from './dates'

export const DAY_WIDTH = 70
export const CARD_WIDTH = 210
export const CARD_HEIGHT = 72
export const AXIS_HEIGHT = 90
const MIN_COLUMN_GAP = 40
const ROW_GAP = 18
// The height of the gap a dependency gets in a column it only passes through.
const PASS_HEIGHT = 8
// How far apart the dependencies of one card leave or reach its side, at most.
const PORT_GAP = 12
const PORT_SPREAD = 44
// How many times the columns are reordered to untangle the dependencies.
const SWEEPS = 6
const PADDING = 28
const HEADER = 56
const MIN_TASK_HEIGHT = 270
// Below this zoom item cards are too small to read, so tasks are shown as summaries.
export const SUMMARY_ZOOM = 0.6
// A summary on the map: a card of one size, whatever its task holds.
const SUMMARY_CARD: Size = { width: 640, height: 350 }
const SUMMARY_GAP = 48
// A summary on the timeline: a row over the task's dates, wide enough for its text.
const SUMMARY_ROW_HEIGHT = 110
const SUMMARY_ROW_GAP = 18
const SUMMARY_MIN_WIDTH = 700
// Timeline: weeks shown before the first task and after the last due date.
const LEADING_DAYS = 7
const TRAILING_DAYS = 42
const TIMELINE_ROW_GAP = 36
// Map: tasks sit in a grid of equal boxes.
const MAP_COLUMN_GAP = 70
const MAP_TASK_GAP = 60
// Boxes stay wide enough for a task's header even when it has few items.
const MAP_MIN_COLUMNS = 3

// One place in a column: a card, or the gap through which a dependency passes a column
// that lies between its two cards.
interface Slot {
  key: string
  item?: Item
  // Keys of the slots it is linked to in the column before and in the column after.
  before: string[]
  after: string[]
}

// A dependency as the slots it goes through, from the card depended on to the dependent one.
interface Route {
  id: string
  slots: Slot[]
}

interface Lane {
  task: Task
  columns: Slot[][]
  routes: Route[]
}

export interface Size {
  width: number
  height: number
}

export interface Point {
  x: number
  y: number
}

type Box = Point & Size

// What a dependency's edge needs besides its two ends, which Svelte Flow supplies.
export interface RouteData extends Record<string, unknown> {
  // Where it passes each column in between: entry and exit, relative to its start.
  via: Point[]
  // How far from the middle of the card's side it leaves and arrives.
  sourceShift: number
  targetShift: number
  // Whether what it waited for is done.
  satisfied: boolean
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

// Items of a task in columns by dependency depth: an item sits one column after the
// deepest item it depends on. A dependency that skips columns gets a slot in each one it
// skips, so that it is drawn between the cards there and not across them.
function laneOf(task: Task): Lane {
  const items = taskItems(task.id)
  const inTask = (item: Item) =>
    item.dependsOn.map(findItem).filter((dep): dep is Item => dep?.taskId === item.taskId)
  const depths = new Map<string, number>()
  const depth = (item: Item): number => {
    let known = depths.get(item.id)
    if (known === undefined) {
      known = Math.max(-1, ...inTask(item).map(depth)) + 1
      depths.set(item.id, known)
    }
    return known
  }

  const columns: Slot[][] = []
  const cards = new Map<string, Slot>()
  for (const item of items) {
    const slot: Slot = { key: item.id, item, before: [], after: [] }
    cards.set(item.id, slot)
    ;(columns[depth(item)] ??= []).push(slot)
  }

  const routes: Route[] = []
  for (const item of items) {
    for (const dep of inTask(item)) {
      const id = `${dep.id}-${item.id}`
      const slots = [cards.get(dep.id)!]
      for (let column = depth(dep) + 1; column < depth(item); column++) {
        const pass: Slot = { key: `${id}@${column}`, before: [], after: [] }
        columns[column].push(pass)
        slots.push(pass)
      }
      slots.push(cards.get(item.id)!)
      for (let index = 1; index < slots.length; index++) {
        slots[index - 1].after.push(slots[index].key)
        slots[index].before.push(slots[index - 1].key)
      }
      routes.push({ id, slots })
    }
  }

  untangle(columns)
  return { task, columns, routes }
}

// Reorders the slots of each column to reduce crossings: each slot moves towards the
// average row of the slots it is linked to in the neighbouring column, sweeping forth and
// back a few times (the barycentre method for layered graphs).
function untangle(columns: Slot[][]) {
  const rows = new Map<string, number>()
  const number = (column: Slot[]) => column.forEach((slot, row) => rows.set(slot.key, row))
  columns.forEach(number)

  const sweep = (column: Slot[], side: 'before' | 'after') => {
    const wanted = new Map(
      column.map((slot) => {
        const linked = slot[side].map((key) => rows.get(key)!)
        const row = rows.get(slot.key)!
        const average = linked.reduce((sum, row) => sum + row, 0) / linked.length
        return [slot.key, linked.length > 0 ? average : row]
      }),
    )
    // Slots that want the same row keep their order.
    column.sort((a, b) => wanted.get(a.key)! - wanted.get(b.key)! || rows.get(a.key)! - rows.get(b.key)!)
    number(column)
  }

  for (let count = 0; count < SWEEPS; count++) {
    for (let index = 1; index < columns.length; index++) sweep(columns[index], 'before')
    for (let index = columns.length - 2; index >= 0; index--) sweep(columns[index], 'after')
  }
}

const slotHeight = (slot: Slot) => (slot.item ? CARD_HEIGHT : PASS_HEIGHT)

function columnHeight(column: Slot[]): number {
  return column.reduce((sum, slot) => sum + slotHeight(slot), 0) + (column.length - 1) * ROW_GAP
}

function widthFor(columns: number, gap: number): number {
  // An empty task is drawn as wide as a task with one card.
  const columnCount = Math.max(columns, 1)
  return PADDING * 2 + columnCount * CARD_WIDTH + (columnCount - 1) * gap
}

// A task cannot be drawn narrower than its cards side by side, or than its summary's text.
export function minTaskWidth(taskId: string, far: boolean): number {
  if (far) return SUMMARY_MIN_WIDTH
  const task = board.tasks.find((task) => task.id === taskId)
  return widthFor(task ? laneOf(task).columns.length : 0, MIN_COLUMN_GAP)
}

// A task as its summary shows it: without its items.
const summaryLane = (task: Task): Lane => ({ task, columns: [], routes: [] })

// The box of a task with its items. All tasks get the same height and, on the map, the
// same width.
function taskBox(lanes: Lane[]): Size {
  const columns = Math.max(MAP_MIN_COLUMNS, ...lanes.map((lane) => lane.columns.length))
  const tallest = Math.max(0, ...lanes.flatMap((lane) => lane.columns.map(columnHeight)))
  return {
    width: widthFor(columns, MAP_COLUMN_GAP),
    height: Math.max(MIN_TASK_HEIGHT, HEADER + PADDING * 2 + tallest),
  }
}

// How many boxes of one size to put side by side so that all of them together are shown
// as large as a window allows, and the zoom at which they then fit it.
function bestGrid(count: number, box: Size, gap: number, window: Size) {
  let best = { columns: 1, zoom: 0 }
  for (let columns = 1; columns <= count; columns++) {
    const rows = Math.ceil(count / columns)
    const zoom = Math.min(
      window.width / (columns * (box.width + gap) - gap),
      window.height / (rows * (box.height + gap) - gap),
    )
    if (zoom > best.zoom) best = { columns, zoom }
  }
  return best
}

// How to show every task at once in a window: with its items where those stay readable,
// else as summaries. On the map, also how many tasks sit side by side.
export function overviewOf(view: View, window: Size): { far: boolean; columns: number } {
  const lanes = board.tasks.map(laneOf)
  const box = taskBox(lanes)
  if (view === 'timeline') {
    const rows = AXIS_HEIGHT + lanes.length * (box.height + TIMELINE_ROW_GAP)
    return { far: window.height / rows < SUMMARY_ZOOM, columns: 1 }
  }
  const near = bestGrid(lanes.length, box, MAP_TASK_GAP, window)
  if (lanes.length === 0 || near.zoom >= SUMMARY_ZOOM) return { far: false, columns: near.columns }
  return { far: true, columns: bestGrid(lanes.length, SUMMARY_CARD, SUMMARY_GAP, window).columns }
}

// One task box with its item cards inside, `columnStep` apart, and the edges of its
// dependencies.
function laneLayout({ task, columns, routes }: Lane, box: Box, columnStep: number): Layout {
  // The middle of each slot's left side, inside the box.
  const places = new Map<string, Point>()
  columns.forEach((column, columnIndex) => {
    let y = HEADER + PADDING
    for (const slot of column) {
      places.set(slot.key, { x: PADDING + columnIndex * columnStep, y: y + slotHeight(slot) / 2 })
      y += slotHeight(slot) + ROW_GAP
    }
  })
  const place = (slot: Slot) => places.get(slot.key)!

  // The dependencies of a card are spread along its side, in the order of where they go.
  const shifts = (end: 'source' | 'target') => {
    const shift = new Map<string, number>()
    const byCard = new Map<string, Route[]>()
    for (const route of routes) {
      const card = route.slots.at(end === 'source' ? 0 : -1)!.key
      byCard.set(card, [...(byCard.get(card) ?? []), route])
    }
    for (const group of byCard.values()) {
      const next = (route: Route) => place(route.slots.at(end === 'source' ? 1 : -2)!).y
      const gap = Math.min(PORT_GAP, PORT_SPREAD / Math.max(group.length - 1, 1))
      group
        .sort((a, b) => next(a) - next(b))
        .forEach((route, index) => shift.set(route.id, (index - (group.length - 1) / 2) * gap))
    }
    return shift
  }
  const sourceShifts = shifts('source')
  const targetShifts = shifts('target')

  const nodes: Node[] = [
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
    ...columns.flat().flatMap((slot) =>
      slot.item
        ? [
            {
              id: slot.item.id,
              type: 'item',
              parentId: task.id,
              position: { x: place(slot).x, y: place(slot).y - CARD_HEIGHT / 2 },
              width: CARD_WIDTH,
              height: CARD_HEIGHT,
              data: {},
              selectable: false,
            },
          ]
        : [],
    ),
  ]

  const edges: Edge[] = routes.map(({ id, slots }) => {
    const source = slots[0]
    const start = { x: place(source).x + CARD_WIDTH, y: place(source).y }
    const data: RouteData = {
      via: slots.slice(1, -1).flatMap((pass) => {
        const { x, y } = place(pass)
        return [
          { x: x - start.x, y: y - start.y },
          { x: x + CARD_WIDTH - start.x, y: y - start.y },
        ]
      }),
      sourceShift: sourceShifts.get(id)!,
      targetShift: targetShifts.get(id)!,
      satisfied: source.item!.status === 'done',
    }
    return {
      id,
      type: 'route',
      source: source.key,
      target: slots.at(-1)!.key,
      selectable: false,
      data,
    }
  })

  return { nodes, edges }
}

export interface Layout {
  nodes: Node[]
  edges: Edge[]
}

const together = (layouts: Layout[]): Layout => ({
  nodes: layouts.flatMap((layout) => layout.nodes),
  edges: layouts.flatMap((layout) => layout.edges),
})

// Tasks as rows on a time axis, each running from its start date to its due date.
function timelineLayout(lanes: Lane[], height: number, rowGap: number, far: boolean): Layout {
  const axis: Node = {
    id: 'axis',
    type: 'axis',
    position: { x: 0, y: -AXIS_HEIGHT },
    width: timelineDays() * DAY_WIDTH,
    height: AXIS_HEIGHT + lanes.length * (height + rowGap),
    data: {},
    draggable: false,
    selectable: false,
    zIndex: -1,
    style: 'pointer-events: none',
  }

  const tasks = lanes.map((lane, index) => {
    const x = dayToX(lane.task.start)
    const width = Math.max(dayToX(lane.task.due) - x, minTaskWidth(lane.task.id, far))
    const y = index * (height + rowGap)
    // Columns spread over the whole bar, so cards read left to right across its time span.
    const count = lane.columns.length
    const columnStep = count > 1 ? (width - PADDING * 2 - CARD_WIDTH) / (count - 1) : 0
    return laneLayout(lane, { x, y, width, height }, columnStep)
  })

  return together([{ nodes: [axis], edges: [] }, ...tasks])
}

// Tasks in a grid of equal boxes, `columns` to a row, the first one at `origin`.
function mapLayout(lanes: Lane[], box: Size, gap: number, columns: number, origin: Point): Layout {
  return together(
    lanes.map((lane, index) => {
      const x = origin.x + (index % columns) * (box.width + gap)
      const y = origin.y + Math.floor(index / columns) * (box.height + gap)
      return laneLayout(lane, { x, y, ...box }, CARD_WIDTH + MAP_COLUMN_GAP)
    }),
  )
}

export interface Arrangement {
  view: View
  // Whether tasks are shown as summaries, without their items.
  far: boolean
  // Map: how many tasks sit side by side, and where the first one is.
  columns: number
  origin: Point
}

export function buildLayout({ view, far, columns, origin }: Arrangement): Layout {
  const lanes = board.tasks.map(far ? summaryLane : laneOf)
  const box = far ? SUMMARY_CARD : taskBox(lanes)
  if (view === 'map') {
    return mapLayout(lanes, box, far ? SUMMARY_GAP : MAP_TASK_GAP, columns, origin)
  }
  return far
    ? timelineLayout(lanes, SUMMARY_ROW_HEIGHT, SUMMARY_ROW_GAP, far)
    : timelineLayout(lanes, box.height, TIMELINE_ROW_GAP, far)
}
