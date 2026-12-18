<script lang="ts">
  // A task on the timeline as seen from afar: a low row over its dates, in place of its items.
  import { fade } from 'svelte/transition'
  import { dueOf, findTask, MANAGER_STATES, managerState, taskItems } from './board.svelte'

  // `left` and `width` are those of the task's box on the canvas.
  let { id, left, width }: { id: string; left: number; width: number } = $props()

  const task = $derived(findTask(id))
  const items = $derived(taskItems(id))
  const done = $derived(items.filter((item) => item.status === 'done').length)
  const state = $derived(managerState(id))
  const due = $derived(task ? dueOf(task) : null)
</script>

{#if task}
  <div
    class="summary {state ?? ''}"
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
            <span class="state" title={MANAGER_STATES[state].title}>{MANAGER_STATES[state].label}</span>
          {/if}
        </div>
        <div class="progress">
          <span class="bar"><span style:width="{items.length ? (done / items.length) * 100 : 0}%"></span></span>
          <span class="count">{items.length ? `${done}/${items.length}` : 'no items'}</span>
          {#if due}
            <span class="due {due.kind}">{due.text}</span>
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

  /* Laid out at the size of text on screen, then enlarged: the further out the canvas is
     zoomed, the less of it there is room for. The text does not stretch over the task's
     dates. It starts where the task's box enters the window (`--shift`), for as long as a
     little of it fits. */
  .card {
    --shift: clamp(
      0px,
      var(--view-left) - var(--left),
      max(0px, var(--width) - 10rem * var(--summary-scale))
    );
    width: min((var(--width) - var(--shift)) / var(--summary-scale), 36rem);
    height: calc(100% / var(--summary-scale));
    container-type: size;
    overflow: hidden;
    transform-origin: 0 0;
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
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .key {
    flex-shrink: 0;
    font-weight: 600;
    color: var(--task);
  }

  .title {
    min-width: 0;
    overflow: hidden;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.25;
    color: var(--text);
    text-overflow: ellipsis;
  }

  .state {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 5px;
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

  .bar {
    flex: 1;
    max-width: 14rem;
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

  @container (max-height: 79px) {
    .body {
      gap: 4px;
      padding: 7px 10px;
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

    .bar {
      flex: none;
      width: 3.5rem;
    }
  }

  /* In a narrow row only the dot of the manager's state is left. */
  @container (max-width: 149px) {
    .state {
      gap: 0;
      padding: 3px;
      font-size: 0;
    }
  }
</style>
