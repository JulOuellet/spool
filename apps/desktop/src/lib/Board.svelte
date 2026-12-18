<script lang="ts">
  import {
    Background,
    SvelteFlow,
    useSvelteFlow,
    useSvelteFlowStore,
    useViewport,
    type CoordinateExtent,
    type Viewport,
  } from '@xyflow/svelte'
  import '@xyflow/svelte/dist/style.css'
  import { onMount, tick, untrack } from 'svelte'
  import AxisNode from './AxisNode.svelte'
  import {
    ADD_MENU,
    addDependency,
    askAbout,
    board,
    closeMenu,
    connect,
    findItem,
    findTask,
    nextItem,
    taskColor,
    toggleMenu,
    ui,
    type View,
  } from './board.svelte'
  import { chat, showStandalone } from './chat.svelte'
  import { cli } from './cli.svelte'
  import { today } from './dates'
  import ItemMenu from './ItemMenu.svelte'
  import ItemNode from './ItemNode.svelte'
  import { enter } from './motion'
  import NewTask from './NewTask.svelte'
  import PlanUsage from './PlanUsage.svelte'
  import {
    AXIS_HEIGHT,
    CARD_HEIGHT,
    CARD_WIDTH,
    cardsSize,
    dayToX,
    READABLE_ZOOM,
    taskLayout,
    timelineFits,
    timelineLayout,
    type Layout,
    type Point,
    type Size,
  } from './layout'
  import QueueDock from './QueueDock.svelte'
  import RouteEdge from './RouteEdge.svelte'
  import TaskHeader from './TaskHeader.svelte'
  import TaskList from './TaskList.svelte'
  import TaskMenu from './TaskMenu.svelte'
  import TimelineTask from './TimelineTask.svelte'

  const nodeTypes = { axis: AxisNode, task: TimelineTask, item: ItemNode }
  const edgeTypes = { route: RouteEdge }
  const MARGIN = 40
  // Room kept clear at the bottom of the board for the queue dock.
  const DOCK_SPACE = 180
  // Each step further out, the text of the summaries is drawn this much larger.
  const SCALE_STEP = 1.5
  const SCALE_STEPS = 4
  // The buttons at the top are cut down to fit a board narrower than this.
  const NARROW = 600
  // The zoom used when flying to a single card of the timeline.
  const READING_ZOOM = 0.85
  // An opened task: the zoom its cards are read at, and how far out at most it is still
  // opened whole.
  const TASK_ZOOM = 1
  const WHOLE_ZOOM = 0.85
  const LEAST_ZOOM = 0.1
  // The timeline is zoomed by the board alone, as far out as its rows need.
  const TIMELINE_MIN_ZOOM = 0.15
  const RESIZE_SETTLE_MS = 120
  const MENU_WIDTH = 320
  const MENU_GAP = 8
  // Where today sits across the window when the timeline opens.
  const TODAY_AT = 0.25

  const flow = useSvelteFlow()
  // The canvas's own state, which it makes anew when it starts: read where it is used.
  const flowStore = $derived(useSvelteFlowStore())
  const viewport = useViewport()

  // The canvas holds the timeline, or the one task that was opened from the list.
  function layout(): Layout {
    if (ui.view === 'timeline') return timelineLayout(ui.far)
    return ui.opened ? taskLayout(ui.opened) : { nodes: [], edges: [] }
  }

  const opening = layout()
  let nodes = $state.raw(opening.nodes)
  let edges = $state.raw(opening.edges)
  // An opened task: the room its cards take, from the canvas's origin on.
  let cards = $state.raw(cardsSize(opening.nodes))
  let dock = $state<HTMLElement>()
  let canvas: HTMLElement
  let width = $state(0)
  let height = $state(0)
  let canvasWidth = $state(0)
  let canvasHeight = $state(0)
  // The height of the buttons at the top, which take more than one row on a narrow board.
  let toolsHeight = $state(0)
  // True while tasks glide to their places in another arrangement.
  let switching = $state(false)
  let settling: ReturnType<typeof setTimeout> | undefined
  let flowReady = $state(false)
  let started = false
  const timeline = $derived(ui.view === 'timeline')
  const listed = $derived(!timeline && ui.opened === null)
  const opened = $derived(timeline ? null : ui.opened)
  // The text of the summaries keeps about one size on screen: it is enlarged by as much as
  // the canvas is zoomed out, in steps, so that zooming lays the summaries out anew only
  // now and then.
  const summaryScale = $derived.by(() => {
    const steps = Math.round(0.3 - Math.log(viewport.current.zoom) / Math.log(SCALE_STEP))
    return SCALE_STEP ** Math.max(0, Math.min(steps, SCALE_STEPS))
  })
  // Timeline: the day at the left of the window, which the text of a summary stays right of.
  const viewLeft = $derived(
    ui.far && timeline ? (MARGIN - viewport.current.x) / viewport.current.zoom : null,
  )
  const taskCount = $derived(board.tasks.length)

  // Timeline: the task under the middle of the window, once its items are shown.
  const taskInView = $derived.by(() => {
    if (!timeline || ui.far) return null
    const { x, y, zoom } = viewport.current
    const centreX = (width / 2 - x) / zoom
    const centreY = (height / 2 - y) / zoom
    const node = nodes.find(
      ({ type, position, width = 0, height = 0 }) =>
        type === 'task' &&
        centreX >= position.x &&
        centreX <= position.x + width &&
        centreY >= position.y &&
        centreY <= position.y + height,
    )
    return node?.id ?? null
  })

  // An opened task cannot be moved out of view: the canvas ends a margin around its cards.
  const translateExtent = $derived<CoordinateExtent>(
    opened
      ? [
          [-MARGIN, -MARGIN],
          [cards.width + MARGIN, cards.height + MARGIN],
        ]
      : [
          [-Infinity, -Infinity],
          [Infinity, Infinity],
        ],
  )

  // The zoom at which all of an opened task shows in a canvas of this size.
  function wholeZoom(size: Size): number {
    return Math.min(
      size.width / (cards.width + 2 * MARGIN),
      size.height / (cards.height + 2 * MARGIN),
    )
  }

  // An opened task is zoomed out no further than to the whole of it.
  const minZoom = $derived.by(() => {
    if (!opened) return TIMELINE_MIN_ZOOM
    const whole = wholeZoom({ width: canvasWidth, height: canvasHeight })
    return Math.max(LEAST_ZOOM, Math.min(TASK_ZOOM, whole))
  })
  // Svelte Flow takes the limits it is given into account for moving by hand only when it
  // starts, so a change is handed to it here.
  $effect(() => flowStore.setMinZoom(minZoom))
  $effect(() => flowStore.setTranslateExtent(translateExtent))

  // The view nearest to this one that keeps an opened task where it can be moved to by
  // hand: what is smaller than the canvas sits in its middle, what is larger fills it.
  function within({ x, y, zoom }: Viewport, size: Size): Viewport {
    const along = (offset: number, room: number, length: number) => {
      const span = (length + 2 * MARGIN) * zoom
      const start = MARGIN * zoom
      if (span <= room) return (room - span) / 2 + start
      return Math.max(room - span + start, Math.min(start, offset))
    }
    return { x: along(x, size.width, cards.width), y: along(y, size.height, cards.height), zoom }
  }

  // The size of the canvas as the page has it now: what is bound to it comes a moment late.
  function canvasSize(): Size {
    const { width, height } = canvas.getBoundingClientRect()
    return { width, height }
  }

  // The canvas changed size around an opened task, or the task lost cards: it is kept in view.
  $effect(() => {
    canvasWidth
    canvasHeight
    cards
    untrack(() => {
      if (!opened || !started) return
      const now = flow.getViewport()
      const zoom = Math.max(now.zoom, minZoom)
      const kept = within({ ...now, zoom }, canvasSize())
      if (kept.x !== now.x || kept.y !== now.y || kept.zoom !== now.zoom) flow.setViewport(kept)
    })
  })

  // Menus open under what was clicked, or above it when that is low in the window.
  const menu = $derived.by(() => {
    const anchor = ui.menuAnchor
    if (!anchor || !ui.selected) return null
    const above = anchor.bottom > height / 2
    return {
      id: ui.selected,
      left: Math.max(MENU_GAP, Math.min(anchor.left, width - MENU_WIDTH - MENU_GAP)),
      top: above ? anchor.top - MENU_GAP : anchor.bottom + MENU_GAP,
      above,
    }
  })

  $effect(() => {
    ui.layoutVersion
    const next = untrack(layout)
    ;({ nodes, edges } = next)
    cards = cardsSize(next.nodes)
  })

  // The opening view needs both the canvas and the window size, which arrive separately.
  $effect(() => {
    if (flowReady && board.loaded && width > 0 && height > 0 && !started) {
      started = true
      untrack(() => showOverview(0))
    }
  })

  // The timeline is scaled to show every task, so it is reframed when their number changes.
  $effect(() => {
    taskCount
    if (started && untrack(() => timeline)) untrack(() => showOverview())
  })

  // Choosing a chat moves the board to its task, or to every task for the main manager's.
  // Moving around the board changes nothing here. A standalone chat belongs to no task: the
  // board stays where it is.
  function follow() {
    const scope = chat.scope
    if (scope === null) showOverview()
    else if (typeof scope === 'number') focusTask(`t${scope}`)
  }

  // The chat changed size, and the board with it: what it shows is framed anew.
  function reframe() {
    if (timeline) follow()
    else if (ui.opened) focusTask(ui.opened)
  }

  const chatLayout = $derived(`${chat.open} ${chat.size} ${chat.share}`)
  let seenChatLayout = untrack(() => chatLayout)
  let seenSelections = untrack(() => chat.selections)
  let chosen = false
  let reframing: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    if (chat.selections === seenSelections && chatLayout === seenChatLayout) return
    chosen ||= chat.selections !== seenSelections
    seenSelections = chat.selections
    seenChatLayout = chatLayout
    // The canvas needs a moment to measure itself after the board changed width, and
    // dragging the chat's edge changes it many times: only the last one counts.
    clearTimeout(reframing)
    reframing = setTimeout(() => {
      if (chosen) follow()
      else reframe()
      chosen = false
    }, RESIZE_SETTLE_MS)
  })

  onMount(connect)

  // Keeps the timeline from being scrolled past its first or last day.
  function clampX(x: number, zoom: number): number {
    const axisWidth = (nodes.find((node) => node.id === 'axis')?.width ?? 0) * zoom
    const leftmost = Math.min(MARGIN, width - MARGIN - axisWidth)
    return Math.max(leftmost, Math.min(MARGIN, x))
  }

  // The fixed timeline view: every row visible, today a quarter of the way across.
  function timelineHome(): Viewport {
    const axisHeight = nodes.find((node) => node.id === 'axis')?.height ?? 1
    // Never magnified: with few tasks the rows keep their natural size.
    const zoom = Math.min(1, (height - MARGIN - DOCK_SPACE) / axisHeight)
    return {
      x: clampX(width * TODAY_AT - dayToX(today()) * zoom, zoom),
      y: MARGIN + AXIS_HEIGHT * zoom,
      zoom,
    }
  }

  function glide() {
    switching = true
    clearTimeout(settling)
    settling = setTimeout(() => (switching = false), 600)
  }

  // Lays the canvas out anew and waits for it to have its nodes.
  async function settle() {
    ui.layoutVersion++
    await tick()
    await new Promise(requestAnimationFrame)
  }

  // Timeline: lays the tasks out with their items or as summaries.
  async function arrange(far: boolean, gliding = true) {
    if (gliding && far !== ui.far) glide()
    ui.far = far
    await settle()
  }

  // Timeline: the part of the canvas that the dock leaves free.
  function room(): Point & Size {
    return { x: MARGIN, y: MARGIN, width: width - 2 * MARGIN, height: height - MARGIN - DOCK_SPACE }
  }

  // Every task at once: the list, or the whole timeline, where tasks have their items if
  // those stay readable and are summaries if not.
  async function showOverview(duration = 500) {
    closeMenu()
    if (!timeline) {
      ui.opened = null
      ui.layoutVersion++
      return
    }
    await arrange(!timelineFits(room().height), duration > 0)
    flow.setViewport(timelineHome(), { duration })
  }

  // Puts a task's items on the canvas. Answers whether the canvas showed something else,
  // which is then not worth gliding away from: the task fades in where it is to be.
  async function open(id: string): Promise<boolean> {
    if (timeline) {
      await arrange(false)
      return false
    }
    const fresh = ui.opened !== id
    ui.opened = id
    await settle()
    return fresh
  }

  // Shows a task with its items: as the board itself, or on the timeline.
  async function focusTask(id: string) {
    closeMenu()
    const fresh = await open(id)
    const duration = fresh ? 0 : 500
    if (timeline) frameOnTimeline(id, duration)
    else flow.setViewport(taskHome(id), { duration })
    if (fresh) enter(canvas)
  }

  // An opened task is shown whole when its cards stay easy to read; a larger one opens on
  // its next item, or where it starts.
  function taskHome(id: string): Viewport {
    const size = canvasSize()
    const whole = wholeZoom(size)
    if (whole >= WHOLE_ZOOM) return within({ x: 0, y: 0, zoom: Math.min(TASK_ZOOM, whole) }, size)
    const next = nextItem(id)
    const place = next && flow.getInternalNode(next.id)?.internals.positionAbsolute
    return place ? around(place, size) : within({ x: MARGIN, y: MARGIN, zoom: TASK_ZOOM }, size)
  }

  // An opened task with the card at `place` in the middle, as far as the task's ends allow.
  function around(place: Point, size: Size): Viewport {
    return within(
      {
        x: size.width / 2 - (place.x + CARD_WIDTH / 2) * TASK_ZOOM,
        y: size.height / 2 - (place.y + CARD_HEIGHT / 2) * TASK_ZOOM,
        zoom: TASK_ZOOM,
      },
      size,
    )
  }

  // Timeline: shows the whole task when its cards stay readable; a long one is shown at its
  // next item instead.
  function frameOnTimeline(id: string, duration: number) {
    const taskWidth = flow.getNode(id)?.width ?? 0
    const next = nextItem(id)
    if (next && taskWidth * READABLE_ZOOM > width - 2 * MARGIN) {
      centreOn(next.id, duration)
    } else {
      const { x, y } = room()
      flow.fitView({
        nodes: [{ id }],
        duration,
        padding: { top: `${y}px`, left: `${x}px`, right: `${x}px`, bottom: `${DOCK_SPACE}px` },
        minZoom: READABLE_ZOOM,
        maxZoom: 1.1,
      })
    }
  }

  async function focusItem(id: string) {
    const task = findItem(id)?.taskId
    if (!task) return
    const fresh = await open(task)
    centreOn(id, fresh ? 0 : 500)
    if (fresh) enter(canvas)
  }

  function centreOn(id: string, duration: number) {
    const position = flow.getInternalNode(id)?.internals.positionAbsolute
    if (!position) return
    if (timeline) {
      // Centre the card in the part of the canvas the dock leaves free.
      const dockOffset = DOCK_SPACE / 2 / READING_ZOOM
      flow.setCenter(position.x + CARD_WIDTH / 2, position.y + CARD_HEIGHT / 2 + dockOffset, {
        zoom: READING_ZOOM,
        duration,
      })
    } else {
      flow.setViewport(around(position, canvasSize()), { duration })
    }
    ui.highlighted = id
    setTimeout(() => (ui.highlighted = null), 1800)
  }

  // What the chat asks to see, such as the item of a subagent.
  $effect(() => {
    const id = ui.reveal
    if (!id) return
    ui.reveal = null
    untrack(() => focusItem(id))
  })

  function switchView(view: View) {
    if (view === ui.view) return
    ui.view = view
    ui.opened = null
    ui.far = false
    showOverview(0)
  }

  // In the timeline the wheel moves through time instead of zooming.
  function onwheel(event: WheelEvent) {
    if (!timeline || (event.target as Element).closest('.dock')) return
    event.preventDefault()
    event.stopPropagation()
    const { x, y, zoom } = viewport.current
    closeMenu()
    flow.setViewport({ x: clampX(x - event.deltaY - event.deltaX, zoom), y, zoom })
  }

  // Escape closes the open menu, else goes back to every task, unless it was pressed
  // where something is being written.
  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return
    if (ui.selected) closeMenu()
    else if (!(event.target as Element).closest('input, textarea, .chat')) showOverview()
  }

  function isOverDock(event: MouseEvent | TouchEvent): boolean {
    const y = 'clientY' in event ? event.clientY : event.changedTouches[0].clientY
    return dock !== undefined && y >= dock.getBoundingClientRect().top
  }
</script>

<svelte:window {onkeydown} />

<div
  class="board"
  class:switching
  class:task={opened}
  style:--task={opened ? taskColor(opened) : null}
  style:--summary-scale={summaryScale}
  style:--view-left={viewLeft === null ? null : `${viewLeft}px`}
  bind:clientWidth={width}
  bind:clientHeight={height}
  onwheelcapture={onwheel}
>
  <!-- First, so that an opened task has it above its canvas. -->
  <div class="top">
    <div class="head">
      {#if opened}
        <!-- Made anew for another task, so that it fades in like the canvas does. -->
        {#key opened}
          <TaskHeader id={opened} onback={() => showOverview()} />
        {/key}
      {/if}
      <div class="tools" bind:clientHeight={toolsHeight}>
        {#if timeline && !ui.far}
          <button class="back" onclick={() => showOverview()} title="Back to every task (Esc)">
            ← Timeline
          </button>
        {/if}
        {#if !opened}
          <NewTask task={taskInView} />
        {/if}
        <div class="views">
          <button aria-pressed={!timeline} onclick={() => switchView('list')}>List</button>
          <button aria-pressed={timeline} onclick={() => switchView('timeline')}>Timeline</button>
        </div>
        {#if board.archived.length > 0}
          <button class="archived" onclick={() => (ui.archivedOpen = true)} title="Archived tasks: reopen or delete them">
            Archived {board.archived.length}
          </button>
        {/if}
        <button onclick={() => (ui.settingsOpen = true)}>Settings</button>
        {#if !chat.open}
          <button onclick={() => (chat.open = true)}>Manager</button>
        {/if}
        <PlanUsage brief={width < NARROW} />
      </div>
    </div>
    {#if cli.warning}
      <p class="cli-warning" role="status">{cli.warning}</p>
    {/if}
  </div>

  <div class="canvas" bind:this={canvas} bind:clientWidth={canvasWidth} bind:clientHeight={canvasHeight}>
  <SvelteFlow
    bind:nodes
    bind:edges
    {nodeTypes}
    {edgeTypes}
    {minZoom}
    maxZoom={1.6}
    zoomOnDoubleClick={false}
    zoomOnScroll={!timeline}
    zoomOnPinch={!timeline}
    panOnDrag={!timeline}
    oninit={() => (flowReady = true)}
    onnodeclick={({ node, event }) => {
      if (node.type === 'task') focusTask(node.id)
      else toggleMenu(node.id, (event.target as Element).closest('.svelte-flow__node')!)
    }}
    onpaneclick={closeMenu}
    onmovestart={closeMenu}
    onconnect={({ source, target }) => addDependency(target, source)}
    onnodedrag={({ event }) => (ui.draggingOverDock = isOverDock(event))}
    onnodedragstop={({ targetNode, event }) => {
      if (targetNode && isOverDock(event)) askAbout(targetNode.id)
      ui.draggingOverDock = false
      // Cards always return to their computed place; dragging is only a gesture.
      ui.layoutVersion++
    }}
  >
    <Background gap={24} patternColor="var(--grid)" />
  </SvelteFlow>
  {#if opened && nodes.length === 0}
    <p class="empty">
      No items yet.
      <button onclick={() => ((ui.menuAnchor = null), (ui.selected = ADD_MENU))}>+ Item</button>
    </p>
  {/if}
  </div>

  {#if listed}
    <div
      class="list"
      style:--rows-width="calc({width}px - 2 * var(--side))"
      style:padding-top="calc({toolsHeight}px + 2 * var(--side))"
      style:padding-bottom="{DOCK_SPACE}px"
    >
      <TaskList onopen={focusTask} />
    </div>
  {/if}

  {#if board.error}
    <p class="notice" role="alert">{board.error}</p>
  {:else if board.loaded && board.tasks.length === 0}
    <p class="notice">No tasks yet. Create one with “+ Task”.</p>
  {/if}

  {#if menu}
    <div
      class="menu"
      class:above={menu.above}
      style:left="{menu.left}px"
      style:top="{menu.top}px"
      style:width="{MENU_WIDTH}px"
    >
      {#if findTask(menu.id)}
        <TaskMenu id={menu.id} />
      {:else}
        <ItemMenu id={menu.id} />
      {/if}
    </div>
  {/if}

  <QueueDock
    bind:element={dock}
    onselect={({ itemId, taskId, raisedBy }) => {
      if (itemId) focusItem(itemId)
      else if (taskId) focusTask(taskId)
      else if (raisedBy.kind === 'standalone_chat') showStandalone(raisedBy.chat_id)
    }}
  />
</div>

<style>
  .board {
    /* How far the buttons at the top, the list and the dock are from the board's edge. */
    --side: 1rem;
    position: relative;
    width: 100%;
    height: 100%;
  }

  /* An opened task is the board: its header, then its canvas down to the dock. */
  .board.task {
    display: flex;
    flex-direction: column;
    background: color-mix(in oklab, var(--task) 5%, var(--bg));
  }

  .canvas {
    position: absolute;
    inset: 0;
  }

  .task .canvas {
    position: relative;
    flex: 1;
    min-height: 0;
    /* Down to the top of the dock (`QueueDock.svelte`). */
    margin-bottom: calc(var(--side) + 140px);
  }

  .board :global(.svelte-flow) {
    background: var(--bg);
  }

  .board.task :global(.svelte-flow) {
    background: none;
  }

  .empty {
    position: absolute;
    top: 50%;
    left: 50%;
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin: 0;
    color: var(--muted);
    white-space: nowrap;
    translate: -50% -50%;
  }

  .board :global(.svelte-flow__edges) {
    transition: opacity 0.25s;
  }

  .board.switching :global(.svelte-flow__edges) {
    opacity: 0;
  }

  .board.switching :global(.svelte-flow__node) {
    transition:
      transform 0.45s ease,
      width 0.45s ease,
      height 0.45s ease;
  }

  /* Items that come back with their task wait for its box to have grown. */
  .board.switching :global(.svelte-flow__node-item) {
    animation: arrive 0.6s;
  }

  @keyframes arrive {
    0%,
    50% {
      opacity: 0;
    }
  }

  .board :global(.svelte-flow__connection-path) {
    stroke: var(--accent);
    stroke-width: 2;
  }

  /* In place of the canvas, between the buttons and the dock. Its rows end where the dock
     does; a scrollbar is right of them, at the board's edge. */
  .list {
    position: absolute;
    inset: 0;
    box-sizing: border-box;
    padding-left: var(--side);
    background: var(--bg);
    animation: view-in var(--view-in) var(--ease-out);
  }

  /* An opened task's canvas, each time another task is put on it (`enter`). */
  .canvas:global(.entering) {
    animation: view-in var(--view-in) var(--ease-out);
  }

  /* The buttons lie over the canvas, which is still reached between them. */
  .top {
    position: absolute;
    top: var(--side);
    left: var(--side);
    right: var(--side);
    z-index: 5;
    pointer-events: none;
  }

  .tools > :global(*),
  .cli-warning {
    pointer-events: auto;
  }

  /* Over an opened task they are a band of their own, with the task's header. */
  .task .top {
    position: relative;
    inset: auto;
    flex: none;
    padding: 0.75rem var(--side);
    pointer-events: auto;
  }

  /* The band itself is drawn apart, so that it fades in under the buttons, which stay. */
  .task .top::before {
    content: '';
    position: absolute;
    inset: 0;
    z-index: -1;
    background: color-mix(in oklab, var(--task) 10%, var(--surface));
    border-bottom: 1px solid color-mix(in oklab, var(--task) 35%, transparent);
    animation: fade-in var(--view-in) var(--ease-out);
  }

  /* The header is left of the buttons, or under them where both do not fit in one row. */
  .head {
    display: flex;
    flex-wrap: wrap-reverse;
    align-items: center;
    gap: 0.6rem 1.5rem;
  }

  .head > :global(header) {
    flex: 1 1 30rem;
  }

  .back {
    margin-right: auto;
  }

  .notice {
    position: absolute;
    top: 5.5rem;
    left: 50%;
    margin: 0;
    padding: 0.5rem 1rem;
    color: var(--muted);
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 10px;
    transform: translateX(-50%);
  }

  .notice[role='alert'] {
    color: var(--danger);
    border-color: var(--danger);
  }

  .menu {
    position: absolute;
    z-index: 20;
  }

  .menu.above {
    translate: 0 -100%;
  }

  .tools {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem 0.75rem;
  }

  .task .tools {
    flex: 0 1 auto;
    margin-left: auto;
  }

  .cli-warning {
    max-width: 20rem;
    margin: 0.5rem 0 0 auto;
    padding: 0.4rem 0.6rem;
    font-size: 12px;
    color: var(--warning);
    background: var(--surface);
    border: 1px solid var(--warning);
    border-radius: 8px;
  }

  .views {
    display: flex;
  }

  .archived {
    color: var(--muted);
    white-space: nowrap;
  }

  .views button {
    border-radius: 0;
  }

  .views button:first-child {
    border-radius: 6px 0 0 6px;
  }

  .views button:last-child {
    border-radius: 0 6px 6px 0;
    border-left: none;
  }

  .board :global(.svelte-flow__attribution) {
    background: none;
    opacity: 0.4;
  }
</style>
