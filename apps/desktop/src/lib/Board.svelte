<script lang="ts">
  import {
    Background,
    SvelteFlow,
    useSvelteFlow,
    useSvelteFlowStore,
    useViewport,
    type Viewport,
  } from '@xyflow/svelte'
  import '@xyflow/svelte/dist/style.css'
  import { onMount, tick, untrack } from 'svelte'
  import AxisNode from './AxisNode.svelte'
  import {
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
  import NewTask from './NewTask.svelte'
  import PlanUsage from './PlanUsage.svelte'
  import {
    AXIS_HEIGHT,
    CARD_HEIGHT,
    CARD_WIDTH,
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
  import TaskList from './TaskList.svelte'
  import TaskMenu from './TaskMenu.svelte'
  import TaskNode from './TaskNode.svelte'

  const nodeTypes = { axis: AxisNode, task: TaskNode, item: ItemNode }
  const edgeTypes = { route: RouteEdge }
  const MARGIN = 40
  // Room kept clear at the bottom of the canvas for the queue dock.
  const DOCK_SPACE = 180
  // How far the buttons at the top are from the canvas's edge.
  const TOOLS_MARGIN = 15
  // Each step further out, the text of the summaries is drawn this much larger.
  const SCALE_STEP = 1.5
  const SCALE_STEPS = 4
  // The buttons at the top are cut down to fit a board narrower than this.
  const NARROW = 600
  // The zoom used when flying to a single card.
  const READING_ZOOM = 0.85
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
  let dock = $state<HTMLElement>()
  let width = $state(0)
  let height = $state(0)
  // The height of the buttons at the top, which take more than one row on a narrow board.
  let toolsHeight = $state(0)
  // True while tasks glide to their places in another arrangement.
  let switching = $state(false)
  let settling: ReturnType<typeof setTimeout> | undefined
  let flowReady = $state(false)
  let started = false
  const timeline = $derived(ui.view === 'timeline')
  const listed = $derived(!timeline && ui.opened === null)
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

  // The task being looked at: the one that was opened from the list, or on the timeline the
  // one under the middle of the window, once its items are shown.
  const taskInView = $derived.by(() => {
    if (!timeline) return ui.opened
    if (ui.far) return null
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

  // An opened task is zoomed out no further than its cards stay readable, or than the whole
  // of it when that is further: the way back to the other tasks is the list.
  const minZoom = $derived.by(() => {
    if (timeline) return TIMELINE_MIN_ZOOM
    const task = nodes.find((node) => node.type === 'task')
    if (!task?.width || !task.height) return READABLE_ZOOM
    const free = room()
    return Math.min(READABLE_ZOOM, free.width / task.width, free.height / task.height)
  })
  // Svelte Flow takes the `minZoom` it is given into account for zooming by hand only when
  // it starts, so a change is handed to it here.
  $effect(() => flowStore.setMinZoom(minZoom))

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
    ;({ nodes, edges } = untrack(layout))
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

  // The part of the canvas that the buttons and the dock leave free.
  function room(): Point & Size {
    const top = timeline ? MARGIN : toolsHeight + 2 * TOOLS_MARGIN
    return { x: MARGIN, y: top, width: width - 2 * MARGIN, height: height - top - DOCK_SPACE }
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
  // which is then not worth gliding away from.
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

  // Shows the whole task when its cards stay readable; a long one opens on its next item instead.
  async function focusTask(id: string) {
    closeMenu()
    const duration = (await open(id)) ? 0 : 500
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
    if (task) centreOn(id, (await open(task)) ? 0 : 500)
  }

  function centreOn(id: string, duration: number) {
    const position = flow.getInternalNode(id)?.internals.positionAbsolute
    if (!position) return
    // Centre the card in the part of the canvas the dock leaves free.
    const dockOffset = DOCK_SPACE / 2 / READING_ZOOM
    flow.setCenter(position.x + CARD_WIDTH / 2, position.y + CARD_HEIGHT / 2 + dockOffset, {
      zoom: READING_ZOOM,
      duration,
    })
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
  style:--summary-scale={summaryScale}
  style:--view-left={viewLeft === null ? null : `${viewLeft}px`}
  bind:clientWidth={width}
  bind:clientHeight={height}
  onwheelcapture={onwheel}
>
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

  {#if listed}
    <div
      class="list"
      style:padding-top="{toolsHeight + 2 * TOOLS_MARGIN}px"
      style:padding-bottom="{DOCK_SPACE}px"
    >
      <TaskList onopen={focusTask} />
    </div>
  {/if}

  <div class="top" style:--margin="{TOOLS_MARGIN}px">
    <div class="tools" bind:clientHeight={toolsHeight}>
      {#if !listed && !ui.far}
        <button class="back" onclick={() => showOverview()} title="Back to every task (Esc)">
          ← {timeline ? 'Timeline' : 'All tasks'}
        </button>
        <!-- The opened task is named here: its own header may be out of view. -->
        {#if !timeline}
          <span class="opened" style:--task={taskColor(ui.opened)} title={findTask(ui.opened)?.title}>
            {findTask(ui.opened)?.key}
          </span>
        {/if}
      {/if}
      <NewTask task={taskInView} />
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
    {#if cli.warning}
      <p class="cli-warning" role="status">{cli.warning}</p>
    {/if}
  </div>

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
    position: relative;
    width: 100%;
    height: 100%;
  }

  .board :global(.svelte-flow) {
    background: var(--bg);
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

  /* In place of the canvas, between the buttons and the dock. */
  .list {
    position: absolute;
    inset: 0;
    box-sizing: border-box;
    padding-inline: 1rem;
    background: var(--bg);
  }

  /* The buttons lie over the canvas, which is still reached between them. */
  .top {
    position: absolute;
    top: var(--margin);
    left: var(--margin);
    right: var(--margin);
    z-index: 5;
    pointer-events: none;
  }

  .tools > :global(*),
  .cli-warning {
    pointer-events: auto;
  }

  .back {
    margin-right: auto;
  }

  .back:has(+ .opened) {
    margin-right: 0;
  }

  .opened {
    align-self: center;
    margin-right: auto;
    font-size: 13px;
    font-weight: 600;
    color: var(--task);
    white-space: nowrap;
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
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem 0.75rem;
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
