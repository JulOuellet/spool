<script lang="ts">
  import { flip } from 'svelte/animate'
  import { fade } from 'svelte/transition'
  import { chat } from './chat.svelte'
  import { focus } from './focus'
  import {
    ask,
    board,
    findItem,
    markHandled,
    moveInQueue,
    raiserTask,
    saveQueuePosition,
    taskColor,
    ui,
    type Request,
  } from './board.svelte'

  let {
    element = $bindable(),
    onselect,
  }: { element?: HTMLElement; onselect: (request: Request) => void } = $props()

  let list: HTMLElement
  let newText = $state('')
  let adding = $state(false)
  // What is typed in each card's reply field, by request id.
  let replies = $state<Record<string, string>>({})
  let dragging = $state<string | null>(null)
  let moved = false
  // Cards animate into place after a swap; ignore the pointer until they settle.
  let lockedUntil = 0
  // Whether each card's text is cut, by request id: only those offer the whole text.
  let cut = $state<Record<string, boolean>>({})
  let opened = $state<string | null>(null)
  const openIndex = $derived(board.queue.findIndex((request) => request.id === opened))
  // How far the opened card's right edge is from the dock's, where the whole text goes.
  let openRight = $state(0)

  function submit(event: SubmitEvent) {
    event.preventDefault()
    const text = newText.trim()
    if (text) ask(text)
    newText = ''
  }

  function handle(event: SubmitEvent, id: string) {
    event.preventDefault()
    markHandled(id, replies[id] ?? '')
    delete replies[id]
  }

  // Who raised a request, as its card says it; nothing for the user's own.
  function origin(request: Request): string {
    const { raisedBy } = request
    if (raisedBy.kind === 'user') return ''
    if (raisedBy.kind === 'standalone_chat') {
      const standalone = chat.chats.find((standalone) => standalone.id === raisedBy.chat_id)
      return `Chat · ${standalone?.name ?? raisedBy.chat_id}`
    }
    return raiserTask(request)?.key ?? 'Manager'
  }

  // A card takes the colour of the task whose manager raised it, else of the task it is
  // about. Without a task, the main manager's has the accent and a standalone chat's none.
  function color(request: Request): string {
    const task = raiserTask(request)?.id ?? request.taskId
    return task || request.raisedBy.kind !== 'root_manager' ? taskColor(task) : 'var(--accent)'
  }

  function watchCut(title: HTMLElement, id: string) {
    const observer = new ResizeObserver(() => (cut[id] = title.scrollHeight > title.clientHeight))
    observer.observe(title)
    return {
      destroy() {
        observer.disconnect()
        delete cut[id]
      },
    }
  }

  function place() {
    const card = list.querySelector<HTMLElement>(`[data-id="${opened}"]`)
    if (!card) return
    // offsetLeft ignores both the list's scrolling and a card still animating into place.
    const left = card.offsetLeft - list.scrollLeft
    openRight = element!.clientWidth - left - card.offsetWidth
    // Scrolled out of sight: its text would hang over other cards.
    if (left + card.offsetWidth < 0 || openRight + card.offsetWidth < 0) opened = null
  }

  $effect(() => {
    if (openIndex >= 0) place()
  })

  function onpointerdown(event: PointerEvent, id: string) {
    if ((event.target as HTMLElement).closest('button, input')) return
    dragging = id
    moved = false
    list.setPointerCapture(event.pointerId)
  }

  function onpointermove(event: PointerEvent) {
    if (!dragging || performance.now() < lockedUntil) return
    const cards = [...list.querySelectorAll<HTMLElement>('[data-id]')]
    const target = cards.find((card) => {
      const rect = card.getBoundingClientRect()
      return card.dataset.id !== dragging && event.clientX >= rect.left && event.clientX <= rect.right
    })
    if (!target) return
    moveInQueue(dragging, board.queue.findIndex((request) => request.id === target.dataset.id))
    moved = true
    lockedUntil = performance.now() + 220
  }

  function onpointerup() {
    const request = board.queue.find((request) => request.id === dragging)
    if (request && moved) saveQueuePosition(request.id)
    if (request && !moved) onselect(request)
    dragging = null
  }

  // A vertical wheel does not scroll a sideways list by itself.
  function onwheel(event: WheelEvent) {
    // The whole text of a card scrolls by itself.
    if ((event.target as HTMLElement).closest('.whole')) return
    event.preventDefault()
    const unit =
      event.deltaMode === WheelEvent.DOM_DELTA_LINE
        ? 40
        : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
          ? list.clientWidth
          : 1
    const sideways = Math.abs(event.deltaX) > Math.abs(event.deltaY)
    // Scrolling down moves further into the queue, which runs to the left.
    list.scrollLeft += (sideways ? event.deltaX : -event.deltaY) * unit
  }
</script>

<svelte:window onkeydown={(event) => event.key === 'Escape' && (opened = null)} />

<section class="dock" class:receiving={ui.draggingOverDock} bind:this={element} {onwheel}>
  <div class="list" bind:this={list} {onpointermove} {onpointerup} onscroll={place} role="list">
    {#each board.queue as request, index (request.id)}
      {@const item = findItem(request.itemId ?? '')}
      {@const from = origin(request)}
      {@const about = item && item.title !== request.text ? item.title : ''}
      <div
        class="card"
        class:now={index === 0}
        class:dragging={dragging === request.id}
        class:open={opened === request.id}
        data-id={request.id}
        style:--task={color(request)}
        role="listitem"
        animate:flip={{ duration: 200 }}
        transition:fade={{ duration: 150 }}
        onpointerdown={(event) => onpointerdown(event, request.id)}
      >
        {#if from || about || index === 0}
          <div class="origin">
            {from}
            {#if about}<span class="about" title={about}>{about}</span>{/if}
            {#if index === 0}<span class="first">now</span>{/if}
          </div>
        {/if}
        <div class="title" use:watchCut={request.id}>{request.text}</div>
        <form class="actions" onsubmit={(event) => handle(event, request.id)}>
          <button class="primary" title="Dealt with: take it out of the queue">Handled</button>
          {#if from}
            <input
              bind:value={replies[request.id]}
              placeholder="Reply…"
              aria-label="Reply to whoever asked"
              title="Your answer, sent with Handled. Enter sends it."
            />
          {/if}
          {#if cut[request.id]}
            <button
              type="button"
              class="more"
              aria-expanded={opened === request.id}
              aria-controls="queue-whole"
              aria-label="The whole text"
              title={opened === request.id ? 'Close the whole text (Esc)' : 'Show the whole text'}
              onclick={() => (opened = opened === request.id ? null : request.id)}
            >
              {opened === request.id ? '▾' : '▴'}
            </button>
          {/if}
        </form>
      </div>
    {:else}
      <p class="empty">
        The queue is empty. Managers put here what they need from you; “+” adds a note of your own.
      </p>
    {/each}

    <!-- Where the next card would land: the end of the queue. -->
    {#if adding}
      <form class="ghost" onsubmit={submit}>
        <input
          bind:value={newText}
          placeholder="What came up?"
          aria-label="New queue item"
          onblur={() => (adding = false)}
          onkeydown={(event) => event.key === 'Escape' && (adding = false)}
          use:focus
        />
        <span class="hint">Enter adds it to the queue</span>
      </form>
    {:else}
      <button class="ghost" onclick={() => (adding = true)} title="Add something to the queue">
        +
      </button>
    {/if}
  </div>

  <!-- Above the dock, so that opening a card moves neither the dock nor the board. -->
  {#if openIndex >= 0}
    {@const request = board.queue[openIndex]}
    <div
      class="whole"
      id="queue-whole"
      style:--task={color(request)}
      style:--right="{openRight}px"
      transition:fade={{ duration: 100 }}
    >
      {request.text}
    </div>
  {/if}
</section>

<style>
  /* The item a request is about. */
  .about {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-weight: 400;
    color: var(--muted);
    text-overflow: ellipsis;
  }

  .dock {
    position: absolute;
    left: 1rem;
    right: 1rem;
    bottom: 1rem;
    z-index: 10;
    display: flex;
    align-items: stretch;
    gap: 1rem;
    height: 140px;
    padding: 0.9rem 1rem;
    box-sizing: border-box;
    background: color-mix(in oklab, var(--surface) 95%, transparent);
    backdrop-filter: blur(14px);
    border: 1px solid var(--border);
    border-radius: 18px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.4);
    transition:
      border-color 0.15s,
      box-shadow 0.15s;
  }

  .dock.receiving {
    border-color: var(--accent);
    box-shadow: 0 0 0 4px color-mix(in oklab, var(--accent) 25%, transparent);
  }

  /* The outline of a card that is not there yet. */
  .ghost {
    flex: 0 0 150px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.4rem;
    box-sizing: border-box;
    padding: 0.55rem 0.7rem;
    font-size: 26px;
    font-weight: 300;
    color: var(--muted);
    background: transparent;
    border: 1.5px dashed var(--border);
    border-radius: 10px;
    transition:
      color 0.15s,
      border-color 0.15s,
      background 0.15s;
  }

  button.ghost:hover {
    color: var(--text);
    background: color-mix(in oklab, var(--accent) 6%, transparent);
    border-color: var(--accent);
  }

  form.ghost {
    flex-basis: 190px;
    align-items: stretch;
    border-color: var(--accent);
  }

  input {
    width: 100%;
    padding: 0;
    font: inherit;
    font-size: 13px;
    font-weight: 500;
    color: var(--text);
    background: transparent;
    border: none;
  }

  input::placeholder {
    color: var(--muted);
  }

  input:focus {
    outline: none;
  }

  .hint {
    font-size: 11px;
    font-weight: 400;
  }

  /* The queue flows to the right: the first item, the one to deal with, sits rightmost. */
  .list {
    flex: 1;
    display: flex;
    flex-direction: row-reverse;
    align-items: stretch;
    gap: 1.6rem;
    /* Room for the glow of the first card, which the scrolling would clip. */
    padding: 4px;
    margin: -4px;
    overflow-x: auto;
    touch-action: none;
  }

  .card {
    position: relative;
    flex: 0 0 190px;
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    padding: 0.55rem 0.7rem;
    box-sizing: border-box;
    background: color-mix(in oklab, var(--task) 10%, var(--raised));
    border: 1px solid var(--border);
    border-left: 6px solid var(--task);
    border-radius: 10px;
    font-size: 13px;
    line-height: 1.3;
    cursor: grab;
    user-select: none;
  }

  .card:not(.now)::after {
    content: '→';
    position: absolute;
    right: -1.3rem;
    top: 50%;
    translate: 0 -50%;
    color: var(--muted);
  }

  /* The one to deal with now. */
  .card.now {
    flex-basis: 230px;
    border-color: var(--task);
    background: color-mix(in oklab, var(--task) 18%, var(--raised));
    animation: now 2s ease-in-out infinite;
  }

  @keyframes now {
    0%,
    100% {
      box-shadow: 0 0 0 0 color-mix(in oklab, var(--task) 55%, transparent);
    }
    50% {
      box-shadow: 0 0 0 4px color-mix(in oklab, var(--task) 20%, transparent);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .card.now {
      box-shadow: 0 0 0 3px color-mix(in oklab, var(--task) 35%, transparent);
      animation: none;
    }
  }

  .card.open {
    border-color: var(--task);
  }

  .card.dragging {
    cursor: grabbing;
    border-color: var(--task);
    background: color-mix(in oklab, var(--task) 24%, var(--raised));
  }

  .origin {
    display: flex;
    gap: 0.4rem;
    white-space: nowrap;
    font-size: 11px;
    font-weight: 600;
    color: var(--task);
  }

  .origin .first {
    margin-left: auto;
    color: var(--text);
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .title {
    font-weight: 500;
    overflow: hidden;
    /* A long word, such as a link, must not widen the card. */
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
  }

  .actions {
    display: flex;
    gap: 0.4rem;
    margin-top: auto;
  }

  .actions button {
    padding: 0.05rem 0.5rem;
    font-size: 11px;
  }

  /* The answer that goes with Handled, for a request a manager raised. */
  .actions input {
    flex: 1;
    /* Takes the room the button leaves, and never widens the card. */
    width: 0;
    padding: 0 0.4rem;
    font-size: 11px;
    font-weight: 400;
    border: 1px solid var(--border);
    border-radius: 5px;
    user-select: text;
  }

  .actions input:focus {
    border-color: var(--task);
  }

  .actions .more {
    margin-left: auto;
    padding-inline: 0.35rem;
    color: var(--muted);
    background: transparent;
    border-color: transparent;
  }

  .actions .more:hover,
  .actions .more[aria-expanded='true'] {
    color: var(--text);
    border-color: var(--border);
  }

  .card:not(.now) .actions > :not(.more) {
    opacity: 0;
    transition: opacity 0.15s;
  }

  .card:not(.now):hover .actions > *,
  .card:not(.now):focus-within .actions > * {
    opacity: 1;
  }

  /* The whole text of the opened card, right above it. */
  .whole {
    position: absolute;
    bottom: calc(100% + 8px);
    right: clamp(0px, var(--right), 100% - min(340px, 100%));
    width: 340px;
    max-width: 100%;
    max-height: min(320px, 50vh);
    overflow-y: auto;
    box-sizing: border-box;
    padding: 0.6rem 0.8rem;
    font-size: 13px;
    line-height: 1.4;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    background: color-mix(in oklab, var(--task) 10%, var(--raised));
    border: 1px solid var(--border);
    border-left: 6px solid var(--task);
    border-radius: 10px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.4);
  }

  .empty {
    flex: 1;
    align-self: center;
    margin: 0;
    text-align: center;
    font-size: 13px;
    color: var(--muted);
  }
</style>
