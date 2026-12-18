<script lang="ts">
  // One task in the list: a line to scan from left to right. Its cells sit in the columns
  // of the list (`TaskList.svelte`), which is what lines them up from row to row.
  import {
    board,
    dueOf,
    findTask,
    managerState,
    nextItem,
    taskItems,
    toggleMenu,
    ui,
  } from './board.svelte'
  import ManagerPill from './ManagerPill.svelte'

  let {
    id,
    dragging,
    onkeydown,
  }: { id: string; dragging: boolean; onkeydown: (event: KeyboardEvent) => void } = $props()

  const task = $derived(findTask(id))
  const items = $derived(taskItems(id))
  const done = $derived(items.filter((item) => item.status === 'done').length)
  const queued = $derived(board.queue.filter((request) => request.taskId === id).length)
  const next = $derived(nextItem(id))
  const state = $derived(managerState(id))
  const due = $derived(task ? dueOf(task) : null)

  // A right click opens the menu too, where its button is.
  function oncontextmenu(event: MouseEvent) {
    event.preventDefault()
    toggleMenu(id, (event.currentTarget as Element).querySelector('.more')!)
  }
</script>

{#if task}
  <div
    class="row"
    class:done={task.done}
    class:dragging
    style:--task="var(--task-{task.color})"
    role="button"
    tabindex="0"
    aria-label="Open {task.key}: {task.title}"
    {onkeydown}
    {oncontextmenu}
  >
    <span class="key" title={task.key}>{task.key}</span>
    <span class="title" title={task.title}>{task.title}</span>
    {#if state}
      <span class="state"><ManagerPill {id} /></span>
    {/if}
    <span class="progress" title={items.length ? `${done} of ${items.length} items done` : 'No items yet'}>
      <span class="bar"><span style:width="{items.length ? (done / items.length) * 100 : 0}%"></span></span>
      {items.length ? `${done}/${items.length}` : '–'}
    </span>
    {#if next}
      <span class="next" title={next.title}>
        <b>{next.status === 'in_progress' ? 'Now' : 'Next'}</b>
        {next.title}
      </span>
    {/if}
    {#if queued > 0}
      <span class="queued" title="What its manager, or you, put in the queue about it">
        {queued} in queue
      </span>
    {/if}
    {#if due}
      <span class="due {due.kind}">{due.text}</span>
    {/if}
    <button
      class="more"
      aria-expanded={ui.selected === id}
      aria-label="Edit, add items, mark done, archive or delete"
      title="Edit, add items, mark done, archive or delete"
      onclick={(event) => toggleMenu(id, event.currentTarget)}
    >
      ⋯
    </button>
  </div>
{/if}

<style>
  .row {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: subgrid;
    align-items: center;
    height: 56px;
    box-sizing: border-box;
    padding-left: 16px;
    font-size: 13px;
    color: var(--muted);
    white-space: nowrap;
    background: color-mix(in oklab, var(--task) 8%, var(--surface));
    border: 1px solid color-mix(in oklab, var(--task) 22%, transparent);
    border-left: 5px solid var(--task);
    border-radius: 10px;
    cursor: pointer;
    user-select: none;
    transition: background 0.15s;
  }

  .row:hover,
  .row:focus-visible {
    background: color-mix(in oklab, var(--task) 15%, var(--surface));
  }

  .row:focus-visible {
    outline: 2px solid var(--task);
    outline-offset: -2px;
  }

  .row.dragging {
    background: color-mix(in oklab, var(--task) 24%, var(--raised));
    border-color: var(--task);
    cursor: grabbing;
  }

  .row.done {
    opacity: 0.55;
  }

  /* Each cell names its column, so a row that lacks one keeps the others in place. */
  .row > * {
    grid-row: 1;
    min-width: 0;
    margin-right: 16px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .key {
    grid-column: 1;
    max-width: 7rem;
    font-weight: 600;
    color: var(--task);
  }

  .title {
    grid-column: 2;
    font-size: 16px;
    font-weight: 500;
    color: var(--text);
  }

  .state {
    grid-column: 3;
    display: flex;
    justify-self: start;
  }

  .progress {
    grid-column: 4;
    display: flex;
    align-items: center;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }

  .bar {
    flex: none;
    width: 3.5rem;
    height: 7px;
    overflow: hidden;
    background: color-mix(in oklab, var(--task) 20%, transparent);
    border-radius: 4px;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--task);
    border-radius: 4px;
    transition: width 0.4s;
  }

  .next {
    grid-column: 5;
    color: var(--text);
  }

  .next b {
    margin-right: 4px;
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--task);
  }

  .queued {
    grid-column: 6;
  }

  .due {
    grid-column: 7;
    justify-self: end;
    font-variant-numeric: tabular-nums;
  }

  .due.soon {
    font-weight: 600;
    color: var(--warning);
  }

  .due.overdue {
    padding: 1px 8px;
    font-weight: 600;
    color: var(--bg);
    background: var(--danger);
    border-radius: 999px;
  }

  .more {
    grid-column: 8;
    margin-right: 8px;
    padding: 0 0.5rem;
    font-size: 17px;
    line-height: 1.5;
    color: var(--muted);
    background: transparent;
    border-color: transparent;
  }

  .more:hover,
  .more[aria-expanded='true'] {
    color: var(--text);
    border-color: var(--border);
  }

  /* What a narrow list leaves out, the least telling first, so that the title keeps its
     room: the next item, then the queue, then the bar, and at last all of the manager's
     state but its dot. */
  @container (max-width: 900px) {
    .next {
      display: none;
    }
  }

  @container (max-width: 720px) {
    .queued {
      display: none;
    }
  }

  @container (max-width: 560px) {
    .bar {
      display: none;
    }

    .row > * {
      margin-right: 12px;
    }

    .key {
      max-width: 4.5rem;
    }
  }

  @container (max-width: 480px) {

    .state {
      --pill-padding: 3px;
    }

    .state :global(.label) {
      display: none;
    }
  }
</style>
