<script lang="ts">
  import { flip } from 'svelte/animate'
  import { fade } from 'svelte/transition'
  import { focus } from './focus'
  import {
    addOneOff,
    board,
    complete,
    findItem,
    findTask,
    markHandled,
    moveInQueue,
    saveQueuePosition,
    taskColor,
    ui,
  } from './board.svelte'

  let {
    element = $bindable(),
    onselect,
  }: { element?: HTMLElement; onselect: (id: string) => void } = $props()

  const queued = $derived(board.queue.map(findItem).filter((item) => item !== undefined))

  let list: HTMLElement
  let newTitle = $state('')
  let adding = $state(false)
  let dragging = $state<string | null>(null)
  let moved = false
  // Cards animate into place after a swap; ignore the pointer until they settle.
  let lockedUntil = 0

  function submit(event: SubmitEvent) {
    event.preventDefault()
    const title = newTitle.trim()
    if (title) addOneOff(title)
    newTitle = ''
  }

  function onpointerdown(event: PointerEvent, id: string) {
    if ((event.target as HTMLElement).closest('button')) return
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
    moveInQueue(dragging, board.queue.indexOf(target.dataset.id!))
    moved = true
    lockedUntil = performance.now() + 220
  }

  function onpointerup() {
    if (dragging && moved) saveQueuePosition(dragging)
    if (dragging && !moved) onselect(dragging)
    dragging = null
  }

  // A vertical wheel does not scroll a sideways list by itself.
  function onwheel(event: WheelEvent) {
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

<section class="dock" class:receiving={ui.draggingOverDock} bind:this={element} {onwheel}>
  <div class="list" bind:this={list} {onpointermove} {onpointerup} role="list">
    {#each queued as item, index (item.id)}
      <div
        class="card"
        class:now={index === 0}
        class:active={item.status === 'in_progress'}
        class:dragging={dragging === item.id}
        data-id={item.id}
        style:--task={taskColor(item.taskId)}
        role="listitem"
        animate:flip={{ duration: 200 }}
        transition:fade={{ duration: 150 }}
        onpointerdown={(event) => onpointerdown(event, item.id)}
      >
        <div class="origin">
          {findTask(item.taskId)?.key ?? 'one-off'}
          {#if index === 0}<span>now</span>{/if}
        </div>
        <div class="title">{item.title}</div>
        {#if item.note}
          <div class="note" title={item.note}>{item.note}</div>
        {/if}
        <div class="actions">
          <button
            class="primary"
            onclick={() => markHandled(item.id)}
            title="Dealt with: take it out of the queue"
          >
            Handled
          </button>
          <button onclick={() => complete(item.id)} title="Mark the item as done">Done</button>
        </div>
      </div>
    {:else}
      <p class="empty">The queue is empty. Drag a card here, or use its “Queue →” button.</p>
    {/each}

    <!-- Where the next card would land: the end of the queue. -->
    {#if adding}
      <form class="ghost" onsubmit={submit}>
        <input
          bind:value={newTitle}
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

</section>

<style>
  .note {
    overflow: hidden;
    padding-left: 0.5rem;
    font-size: 0.75rem;
    color: var(--warning);
    white-space: nowrap;
    text-overflow: ellipsis;
    border-left: 2px solid var(--warning);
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
    height: 132px;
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
    box-shadow: 0 0 0 2px color-mix(in oklab, var(--task) 45%, transparent);
    animation: now 2s step-end infinite;
  }

  /* Two rings in turn, not a glow that grows: see the note on the chat's markers in
     Chat.svelte. This card is on screen whenever the queue is not empty. */
  @keyframes now {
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

  .card.active:not(.now) {
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--task) 25%, transparent);
  }

  .card.dragging {
    cursor: grabbing;
    border-color: var(--task);
    background: color-mix(in oklab, var(--task) 24%, var(--raised));
  }

  .origin {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    font-weight: 600;
    color: var(--task);
  }

  .origin span {
    color: var(--text);
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .title {
    flex: 1;
    font-weight: 500;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  .actions {
    display: flex;
    gap: 0.4rem;
  }

  .actions button {
    padding: 0.05rem 0.5rem;
    font-size: 11px;
  }

  .card:not(.now) .actions {
    opacity: 0;
    transition: opacity 0.15s;
  }

  .card:hover .actions {
    opacity: 1;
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
