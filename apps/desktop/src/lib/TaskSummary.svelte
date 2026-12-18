<script lang="ts">
  import { fade } from 'svelte/transition'
  import { board, findTask, nextItem, numeric, taskItems, ui, urgency } from './board.svelte'
  import { statusOf } from './chat.svelte'
  import { describeDue, formatDay } from './dates'

  // `left` and `width` are those of the task's box on the canvas.
  let { id, left, width }: { id: string; left: number; width: number } = $props()

  const task = $derived(findTask(id))
  const items = $derived(taskItems(id))
  const done = $derived(items.filter((item) => item.status === 'done').length)
  const queued = $derived(board.queue.filter((request) => request.taskId === id).length)
  const next = $derived(nextItem(id))
  const manager = $derived(statusOf(numeric(id)))

  // What the task's manager is up to or left unread, the most pressing first.
  const state = $derived.by(() => {
    if (manager?.asking) {
      return { kind: 'asking', label: 'needs you', title: 'Its manager is waiting for your answer' }
    }
    if (manager?.busy) return { kind: 'working', label: 'working', title: 'Its manager is working' }
    if (manager?.unread === 'failed') {
      const title = 'Its manager ran into an error; open its chat to read'
      return { kind: 'failed', label: 'failed', title }
    }
    if (manager?.unread) {
      return { kind: 'unread', label: 'unread', title: 'Its manager finished; open its chat to read' }
    }
    return null
  })

  // A date that is near or past says how near; one that is far off is only named.
  const due = $derived.by(() => {
    if (!task || task.done) return { kind: '', text: 'done' }
    if (!task.hasDue) return null
    const kind = urgency(task)
    return { kind, text: kind ? describeDue(task.due) : formatDay(task.due) }
  })
</script>

{#if task}
  <div
    class="summary {state?.kind}"
    class:row={ui.view === 'timeline'}
    style:--left="{left}px"
    style:--width="{width}px"
    in:fade={{ duration: 250 }}
  >
    <div class="card">
      <div class="body">
        <div class="head">
          <span class="key">{task.key}</span>
          <span class="title">{task.title}</span>
          {#if state}
            <span class="state" title={state.title}>{state.label}</span>
          {/if}
        </div>
        <div class="progress">
          <span class="bar"><span style:width="{items.length ? (done / items.length) * 100 : 0}%"></span></span>
          <span class="count">{items.length ? `${done}/${items.length}` : 'no items'}</span>
          {#if due}
            <span class="due {due.kind}">{due.text}</span>
          {/if}
        </div>
        <div class="foot">
          {#if next}
            <span class="next">
              <b>{next.status === 'in_progress' ? 'Now' : 'Next'}</b>
              {next.title}
            </span>
          {/if}
          {#if queued > 0}
            <span class="queued">{queued} in queue</span>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .summary {
    position: absolute;
    inset: 0;
  }

  /* A manager that waits for the user, or failed, is seen from afar: a line around the
     task's box, over its own border. */
  .summary.asking::after,
  .summary.failed::after {
    content: '';
    position: absolute;
    inset: -1px -6px -1px -1px;
    border: calc(2px * var(--summary-scale)) solid var(--warning);
    border-radius: 14px;
    pointer-events: none;
  }

  .summary.failed::after {
    border-color: var(--danger);
  }

  /* Laid out at the size of text on screen, then enlarged to fill the task's box: the
     further out the canvas is zoomed, the less of it there is room for. */
  .card {
    width: calc(100% / var(--summary-scale));
    height: calc(100% / var(--summary-scale));
    container-type: size;
    overflow: hidden;
    transform-origin: 0 0;
    transform: scale(var(--summary-scale));
  }

  /* On the timeline the text does not stretch over the task's dates. It starts where the
     task's box enters the window (`--shift`), for as long as a little of it fits. */
  .row .card {
    --shift: clamp(
      0px,
      var(--view-left) - var(--left),
      max(0px, var(--width) - 10rem * var(--summary-scale))
    );
    width: min((var(--width) - var(--shift)) / var(--summary-scale), 36rem);
    transform: translateX(var(--shift)) scale(var(--summary-scale));
  }

  .body {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 6px;
    height: 100%;
    padding: 12px 14px;
    font-size: 12px;
    line-height: 1.3;
    color: var(--muted);
    white-space: nowrap;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px 8px;
  }

  .key {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 600;
    color: var(--task);
  }

  /* On a card the title has the lines under the key to itself. */
  .title {
    order: 1;
    flex-basis: 100%;
    display: -webkit-box;
    overflow: hidden;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.25;
    color: var(--text);
    white-space: normal;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  .row .head {
    flex-wrap: nowrap;
    min-width: 0;
  }

  .row .key {
    flex-shrink: 0;
  }

  .row .title {
    order: 0;
    flex: 0 1 auto;
    display: block;
    min-width: 0;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .state {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 5px;
    margin-left: auto;
    padding: 1px 8px;
    font-size: 11px;
    font-weight: 600;
    color: var(--accent);
    border: 1px solid color-mix(in oklab, currentColor 50%, transparent);
    border-radius: 999px;
  }

  .state::before {
    content: '';
    width: 6px;
    height: 6px;
    background: currentColor;
    border-radius: 50%;
  }

  .row .state {
    margin-left: 0;
  }

  .working .state {
    color: var(--task);
  }

  .working .state::before {
    animation: working 1.4s step-end infinite;
  }

  @keyframes working {
    50% {
      background: color-mix(in oklab, var(--task) 30%, transparent);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .working .state::before {
      animation: none;
    }
  }

  .asking .state {
    color: var(--bg);
    background: var(--warning);
    border-color: var(--warning);
  }

  .failed .state {
    color: var(--bg);
    background: var(--danger);
    border-color: var(--danger);
  }

  .progress {
    display: flex;
    align-items: center;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }

  /* Keeps the card's last lines at its bottom. */
  .summary:not(.row) .progress {
    margin-top: auto;
  }

  .row .bar {
    max-width: 14rem;
  }

  .bar {
    flex: 1;
    height: 5px;
    overflow: hidden;
    background: color-mix(in oklab, var(--task) 20%, transparent);
    border-radius: 3px;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--task);
    border-radius: 3px;
    transition: width 0.4s;
  }

  .due.soon {
    font-weight: 600;
    color: var(--warning);
  }

  .due.overdue {
    padding: 0 7px;
    font-weight: 600;
    color: var(--bg);
    background: var(--danger);
    border-radius: 999px;
  }

  .foot {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .foot:empty {
    display: none;
  }

  .next {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text);
  }

  .next b {
    margin-right: 3px;
    font-size: 10px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--task);
  }

  .queued {
    flex-shrink: 0;
    margin-left: auto;
  }

  @container (max-height: 119px) {
    .foot {
      display: none;
    }

    .title {
      -webkit-line-clamp: 1;
      line-clamp: 1;
    }
  }

  @container (max-height: 79px) {
    .body {
      gap: 4px;
      padding: 7px 10px;
    }

    .summary:not(.row) .progress {
      display: none;
    }
  }

  /* A low row has one line: its progress follows its title. */
  @container (max-height: 55px) {
    .body {
      flex-direction: row;
      align-items: center;
      justify-content: flex-start;
      gap: 14px;
      padding-block: 0;
    }

    /* What of it does not fit after the title is left out, not cut: it wraps to a line
       that is not shown. The empty first part lets the bar wrap too. */
    .progress {
      flex: 0 100 auto;
      flex-wrap: wrap;
      align-content: flex-start;
      height: 1.3em;
      overflow: hidden;
    }

    .progress::before {
      content: '';
      height: 1.3em;
    }

    .row .bar {
      flex: none;
      width: 3.5rem;
    }
  }

  /* In a narrow card only the dot of the manager's state is left. */
  @container (max-width: 149px) {
    .state {
      gap: 0;
      padding: 3px;
      font-size: 0;
    }
  }
</style>
