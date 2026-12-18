<script lang="ts">
  import {
    Background,
    Panel,
    SvelteFlow,
    useSvelteFlow,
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
  import { AXIS_HEIGHT, buildLayout, CARD_HEIGHT, CARD_WIDTH, dayToX } from './layout'
  import QueueDock from './QueueDock.svelte'
  import RouteEdge from './RouteEdge.svelte'
  import TaskMenu from './TaskMenu.svelte'
  import TaskNode from './TaskNode.svelte'

  const nodeTypes = { axis: AxisNode, task: TaskNode, item: ItemNode }
  const edgeTypes = { route: RouteEdge }
  const MARGIN = 40
  // Room kept clear at the bottom of the canvas for the queue dock.
  const DOCK_SPACE = 180
  // Below this zoom, cards are too small to read, so tasks collapse into summaries.
  const SUMMARY_ZOOM = 0.6
  // The zoom used when flying to a single card.
  const READING_ZOOM = 0.85
  const RESIZE_SETTLE_MS = 120
  const MENU_WIDTH = 320
  const MENU_GAP = 8
  // Where today sits across the window when the timeline opens.
  const TODAY_AT = 0.25
  const padding = {
    top: `${MARGIN}px`,
    left: `${MARGIN}px`,
    right: `${MARGIN}px`,
    bottom: `${DOCK_SPACE}px`,
  } as const

  const flow = useSvelteFlow()
  const viewport = useViewport()

  const opening = buildLayout(ui.view)
  let nodes = $state.raw(opening.nodes)
  let edges = $state.raw(opening.edges)
  let dock = $state<HTMLElement>()
  let width = $state(0)
  let height = $state(0)
  // True while tasks glide between their timeline and map positions.
  let switching = $state(false)
  let flowReady = $state(false)
  let opened = false
  const timeline = $derived(ui.view === 'timeline')
  const far = $derived(viewport.current.zoom < SUMMARY_ZOOM)
  const taskCount = $derived(board.tasks.length)

  // The task being looked at: the one under the middle of the window, once zoomed in
  // far enough to read its items.
  const taskInView = $derived.by(() => {
    if (far) return null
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
    ;({ nodes, edges } = untrack(() => buildLayout(ui.view)))
  })

  // The opening view needs both the canvas and the window size, which arrive separately.
  $effect(() => {
    if (flowReady && board.loaded && width > 0 && height > 0 && !opened) {
      opened = true
      // Wait for the loaded tasks to be laid out before framing them.
      tick().then(() => requestAnimationFrame(() => showOverview(0)))
    }
  })

  // The timeline is scaled to show every task, so it is reframed when their number changes.
  $effect(() => {
    taskCount
    if (opened && untrack(() => timeline)) tick().then(() => showOverview())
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

  function showOverview(duration = 500) {
    closeMenu()
    if (timeline) {
      flow.setViewport(timelineHome(), { duration })
    } else {
      flow.fitView({ duration, padding, maxZoom: 1 })
    }
  }

  // Shows the whole task when its cards stay readable; a long one opens on its next item instead.
  function focusTask(id: string) {
    closeMenu()
    const taskWidth = flow.getNode(id)?.width ?? 0
    const next = nextItem(id)
    if (next && taskWidth * SUMMARY_ZOOM > width - 2 * MARGIN) {
      focusItem(next.id)
    } else {
      flow.fitView({ nodes: [{ id }], duration: 500, padding, maxZoom: 1.1 })
    }
  }

  function focusItem(id: string) {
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

  async function switchView(view: View) {
    if (view === ui.view) return
    switching = true
    ui.view = view
    ui.layoutVersion++
    await tick()
    requestAnimationFrame(() => showOverview())
    setTimeout(() => (switching = false), 600)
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
  class:far
  class:switching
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
      <button onclick={() => showOverview()} disabled={far}>
        ← {timeline ? 'Timeline' : 'All tasks'}
      </button>
    </Panel>
    <Panel position="top-right">
      <div class="tools">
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
      </div>
      <div class="usage"><PlanUsage /></div>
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

  .board.far :global(.svelte-flow__edges),
  .board.switching :global(.svelte-flow__edges) {
    opacity: 0;
  }

  .board.switching :global(.svelte-flow__node) {
    transition:
      transform 0.45s ease,
      width 0.45s ease;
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
    gap: 0.75rem;
  }

  .usage {
    margin-top: 0.5rem;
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
