<script lang="ts">
  import {
    Background,
    Panel,
    SvelteFlow,
    useSvelteFlow,
    useViewport,
    type Node,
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
    findTask,
    nextItem,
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
    buildLayout,
    CARD_HEIGHT,
    CARD_WIDTH,
    dayToX,
    overviewOf,
    SUMMARY_ZOOM,
    type Point,
    type Size,
  } from './layout'
  import QueueDock from './QueueDock.svelte'
  import RouteEdge from './RouteEdge.svelte'
  import TaskMenu from './TaskMenu.svelte'
  import TaskNode from './TaskNode.svelte'

  const nodeTypes = { axis: AxisNode, task: TaskNode, item: ItemNode }
  const edgeTypes = { route: RouteEdge }
  const MARGIN = 40
  // Room kept clear at the bottom of the canvas for the queue dock.
  const DOCK_SPACE = 180
  // How far the buttons at the top are from the canvas's edge.
  const TOOLS_MARGIN = 15
  // Summaries are never shown larger than this, which keeps them under SUMMARY_ZOOM.
  const FAR_ZOOM = 0.58
  // Each step further out, the text of the summaries is drawn this much larger.
  const SCALE_STEP = 1.5
  const SCALE_STEPS = 4
  // The buttons at the top are cut down to fit a board narrower than this.
  const NARROW = 700
  // The zoom used when flying to a single card.
  const READING_ZOOM = 0.85
  const RESIZE_SETTLE_MS = 120
  const MENU_WIDTH = 320
  const MENU_GAP = 8
  // Where today sits across the window when the timeline opens.
  const TODAY_AT = 0.25

  const flow = useSvelteFlow()
  const viewport = useViewport()

  // Map: how many tasks sit side by side, and where the first one is.
  let columns = 2
  let origin: Point = { x: 0, y: 0 }
  const layout = () => buildLayout({ view: ui.view, far: ui.far, columns, origin })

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
  let opened = false
  const timeline = $derived(ui.view === 'timeline')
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

  // The task being looked at: the one under the middle of the window, once zoomed in
  // far enough to read its items.
  const taskInView = $derived.by(() => {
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
    if (flowReady && board.loaded && width > 0 && height > 0 && !opened) {
      opened = true
      untrack(() => showOverview(0))
    }
  })

  // The timeline is scaled to show every task, so it is reframed when their number changes.
  $effect(() => {
    taskCount
    if (opened && untrack(() => timeline)) untrack(() => showOverview())
  })

  // The board frames the chosen chat's task (everything, for the root manager) when a chat
  // is chosen and when the chat changes size. Moving around the board changes nothing here.
  const chatLayout = $derived(`${chat.selections} ${chat.open} ${chat.size} ${chat.width}`)
  let seenChatLayout = untrack(() => chatLayout)
  let reframing: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    if (chatLayout === seenChatLayout) return
    seenChatLayout = chatLayout
    const scope = untrack(() => chat.scope)
    // The canvas needs a moment to measure itself after the board changed width, and
    // dragging the chat's edge changes it many times: only the last one counts.
    clearTimeout(reframing)
    // A standalone chat belongs to no task: the board stays where it is.
    if (typeof scope === 'string') return
    reframing = setTimeout(() => (scope === null ? showOverview() : focusTask(`t${scope}`)), RESIZE_SETTLE_MS)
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

  // Lays the tasks out with their items or as summaries, and waits for the canvas to
  // have them.
  async function arrange(far: boolean, side = columns, gliding = true) {
    if (gliding && (far !== ui.far || side !== columns)) glide()
    ui.far = far
    columns = side
    ui.layoutVersion++
    await tick()
    await new Promise(requestAnimationFrame)
  }

  // The part of the canvas that the buttons and the dock leave free.
  function room(): Point & Size {
    const top = timeline ? MARGIN : toolsHeight + 2 * TOOLS_MARGIN
    return { x: MARGIN, y: top, width: width - 2 * MARGIN, height: height - top - DOCK_SPACE }
  }

  // Every task at once: with its items if those stay readable, else as summaries.
  async function showOverview(duration = 500) {
    closeMenu()
    const free = room()
    const overview = overviewOf(ui.view, free)
    await arrange(overview.far, overview.columns, duration > 0)
    if (timeline) {
      flow.setViewport(timelineHome(), { duration })
      return
    }
    // In the middle of the free part, which fitView does not do below its largest zoom.
    const tasks = flow.getNodesBounds(nodes.filter((node) => node.type === 'task'))
    const zoom = Math.min(
      ui.far ? FAR_ZOOM : 1,
      free.width / tasks.width,
      free.height / tasks.height,
    )
    const x = free.x + (free.width - tasks.width * zoom) / 2 - tasks.x * zoom
    const y = free.y + (free.height - tasks.height * zoom) / 2 - tasks.y * zoom
    flow.setViewport({ x, y, zoom }, { duration })
  }

  // Zooming across SUMMARY_ZOOM by hand swaps items and summaries. The canvas is in the
  // middle of a zoom then, so it is left alone and the map is moved instead: the task
  // under the pointer stays under it.
  function swap(far: boolean, pointer: Point) {
    const tasks = () => nodes.filter((node) => node.type === 'task')
    // The place in a task's box that is nearest to the pointer, as a share of the box.
    const share = ({ position, width = 1, height = 1 }: Node) => ({
      x: Math.max(0, Math.min(1, (pointer.x - position.x) / width)),
      y: Math.max(0, Math.min(1, (pointer.y - position.y) / height)),
    })
    const place = ({ position, width = 1, height = 1 }: Node, { x, y }: Point) => ({
      x: position.x + x * width,
      y: position.y + y * height,
    })
    const distance = (node: Node) => {
      const nearest = place(node, share(node))
      return Math.hypot(pointer.x - nearest.x, pointer.y - nearest.y)
    }
    const [before] = tasks().sort((a, b) => distance(a) - distance(b))
    glide()
    ui.far = far
    ;({ nodes, edges } = layout())
    const after = tasks().find((node) => node.id === before?.id)
    if (!before || !after) return
    const kept = share(before)
    const [was, is] = [place(before, kept), place(after, kept)]
    origin = { x: origin.x + was.x - is.x, y: origin.y + was.y - is.y }
    ;({ nodes, edges } = layout())
  }

  // Shows the whole task when its cards stay readable; a long one opens on its next item instead.
  async function focusTask(id: string) {
    closeMenu()
    await arrange(false)
    const taskWidth = flow.getNode(id)?.width ?? 0
    const next = nextItem(id)
    if (next && taskWidth * SUMMARY_ZOOM > width - 2 * MARGIN) {
      focusItem(next.id)
    } else {
      const { x, y } = room()
      flow.fitView({
        nodes: [{ id }],
        duration: 500,
        padding: { top: `${y}px`, left: `${x}px`, right: `${x}px`, bottom: `${DOCK_SPACE}px` },
        minZoom: SUMMARY_ZOOM,
        maxZoom: 1.1,
      })
    }
  }

  async function focusItem(id: string) {
    if (ui.far) await arrange(false)
    const position = flow.getInternalNode(id)?.internals.positionAbsolute
    if (!position) return
    // Centre the card in the part of the canvas the dock leaves free.
    const dockOffset = DOCK_SPACE / 2 / READING_ZOOM
    flow.setCenter(position.x + CARD_WIDTH / 2, position.y + CARD_HEIGHT / 2 + dockOffset, {
      zoom: READING_ZOOM,
      duration: 500,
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
    glide()
    ui.view = view
    showOverview()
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

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return
    if (ui.selected) closeMenu()
    else showOverview()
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
    minZoom={0.15}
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
    onmove={(event, { zoom }) => {
      if (!event || timeline || zoom < SUMMARY_ZOOM === ui.far) return
      const at = 'clientX' in event ? event : { clientX: width / 2, clientY: height / 2 }
      swap(!ui.far, flow.screenToFlowPosition({ x: at.clientX, y: at.clientY }))
    }}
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
    <Panel position="top-left">
      <button onclick={() => showOverview()} disabled={ui.far}>
        ← {timeline ? 'Timeline' : 'All tasks'}
      </button>
    </Panel>
    <Panel position="top-right">
      <div class="tools" bind:clientHeight={toolsHeight}>
        <NewTask task={taskInView} />
        <div class="views">
          <button aria-pressed={timeline} onclick={() => switchView('timeline')}>Timeline</button>
          <button aria-pressed={!timeline} onclick={() => switchView('map')}>Map</button>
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
    </Panel>
  </SvelteFlow>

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

  button:disabled {
    opacity: 0;
    pointer-events: none;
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
