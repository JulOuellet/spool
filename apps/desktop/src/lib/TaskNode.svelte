<script lang="ts">
  import { NodeResizeControl, ResizeControlVariant, type NodeProps } from '@xyflow/svelte'
  import {
    board,
    findTask,
    nextItem,
    numeric,
    saveDue,
    setDue,
    taskColor,
    taskDir,
    taskItems,
    toggleMenu,
    ui,
  } from './board.svelte'
  import { statusOf } from './chat.svelte'
  import { addDays, daysBetween, describeDue, formatDay, today } from './dates'
  import { DAY_WIDTH, minTaskWidth } from './layout'

  let { id }: NodeProps = $props()

  const task = $derived(findTask(id))
  const items = $derived(taskItems(id))
  const done = $derived(items.filter((item) => item.status === 'done').length)
  const queued = $derived(board.queue.filter((request) => request.taskId === id).length)
  const next = $derived(nextItem(id))
  const daysLeft = $derived(task?.hasDue ? daysBetween(today(), task.due) : Infinity)
  const urgency = $derived(task?.done ? '' : daysLeft < 0 ? 'overdue' : daysLeft <= 3 ? 'soon' : '')
  const dueText = $derived.by(() => {
    if (task?.done) return 'done'
    return task?.hasDue ? `${formatDay(task.due)} · ${describeDue(task.due)}` : 'no due date'
  })

  function onmenu(event: MouseEvent) {
    // A click on the task itself zooms to it.
    event.stopPropagation()
    toggleMenu(id, event.currentTarget as Element)
  }
  const manager = $derived(statusOf(numeric(id)))
  const progress = $derived(items.length === 0 ? 0 : (done / items.length) * 100)
</script>

<!-- What the task's manager is up to, or left unread in its chat. -->
{#snippet marker()}
  {#if manager?.asking}
    <span class="manager asking" title="Its manager is waiting for your answer">needs you</span>
  {:else if manager?.busy}
    <span class="manager" title="Its manager is working">working</span>
  {:else if manager?.unread === 'failed'}
    <span class="manager failed" title="Its manager ran into an error; open its chat to read">
      failed
    </span>
  {:else if manager?.unread}
    <span class="manager unread" title="Its manager finished; open its chat to read">
      unread
    </span>
  {/if}
{/snippet}

{#if task}
  <div class="task" class:done={task.done} style:--task={taskColor(id)}>
    <header>
      <span class="key">{task.key}</span>
      <span class="name">{task.title}</span>
      {@render marker()}
      <button
        class="more nodrag"
        aria-expanded={ui.selected === id}
        onclick={onmenu}
        title="Add items, mark done, archive or delete"
      >
        + Item · ⋯
      </button>
      <span class="due {urgency}">{dueText}</span>
      <span class="count">{done}/{items.length}</span>
    </header>
    <div class="dir" title="The folder this task's manager runs in. Change it from the ⋯ menu.">
      {taskDir(task)}
    </div>

    <div class="summary">
      <div class="top">
        <span class="key">{task.key}</span>
        {@render marker()}
        <span class="due {urgency}">{dueText}</span>
      </div>
      <div class="name">{task.title}</div>
      <div class="bar"><div style:width="{progress}%"></div></div>
      <div class="facts">
        {done} of {items.length} done{queued > 0 ? ` · ${queued} in queue` : ''}
      </div>
      {#if next}
        <div class="next">
          <span>{next.status === 'in_progress' ? 'Now' : 'Next'}</span>
          {next.title}
        </div>
      {/if}
    </div>

    {#if ui.view === 'timeline'}
      <!-- Dragging the right edge moves the due date. -->
      <NodeResizeControl
        position="right"
        variant={ResizeControlVariant.Line}
        minWidth={minTaskWidth(id)}
        onResize={(_, { width }) => setDue(id, addDays(task.start, Math.round(width / DAY_WIDTH)))}
        onResizeEnd={() => {
          saveDue(id)
          ui.layoutVersion++
        }}
      />
    {/if}
  </div>
{/if}

<style>
  .task {
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    position: relative;
    background: color-mix(in oklab, var(--task) 9%, var(--surface));
    border: 1px solid color-mix(in oklab, var(--task) 30%, transparent);
    border-right: 6px solid var(--task);
    border-radius: 14px;
    cursor: pointer;
  }

  header {
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
    padding: 1rem 1.75rem 0;
    font-size: 15px;
    white-space: nowrap;
    transition: opacity 0.25s;
  }

  /* Sits in the header's band, under the title. */
  .dir {
    position: absolute;
    top: 2.45rem;
    left: 1.75rem;
    right: 1.75rem;
    overflow: hidden;
    font:
      11px ui-monospace,
      monospace;
    color: var(--muted);
    white-space: nowrap;
    text-overflow: ellipsis;
    transition: opacity 0.25s;
  }

  :global(.far) .dir {
    opacity: 0;
  }

  .key {
    font-weight: 600;
    color: var(--task);
  }

  /* In a narrow box the title gives way, so the rest of the header stays inside. */
  header > * {
    flex-shrink: 0;
  }

  header .name {
    flex-shrink: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 500;
  }

  .manager {
    padding: 0 0.45rem;
    font-size: 12px;
    color: var(--task);
    border: 1px solid color-mix(in oklab, var(--task) 50%, transparent);
    border-radius: 999px;
    animation: working 1.4s ease-in-out infinite;
  }

  .manager.asking {
    color: var(--bg);
    background: var(--warning);
    border-color: var(--warning);
    animation: none;
  }

  .manager.unread {
    color: var(--accent);
    border-color: color-mix(in oklab, var(--accent) 50%, transparent);
    animation: none;
  }

  .manager.failed {
    color: var(--danger);
    border-color: color-mix(in oklab, var(--danger) 50%, transparent);
    animation: none;
  }

  @keyframes working {
    50% {
      opacity: 0.45;
    }
  }

  .task.done {
    opacity: 0.6;
  }

  .more {
    padding: 0 0.5rem;
    font-size: 13px;
    color: var(--muted);
    background: transparent;
  }

  .more:hover,
  .more[aria-expanded='true'] {
    color: var(--text);
  }

  .due {
    margin-left: auto;
    color: var(--muted);
  }

  .due.soon {
    color: var(--warning);
    font-weight: 600;
  }

  .due.overdue {
    color: var(--danger);
    font-weight: 600;
  }

  .count {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .summary {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 0.35rem;
    padding: 0 2rem;
    overflow: hidden;
    white-space: nowrap;
    opacity: 0;
    pointer-events: none;
    transition: opacity 0.25s;
  }

  .top {
    display: flex;
    align-items: baseline;
    font-size: 28px;
  }

  .top .manager {
    margin-left: 0.6rem;
    font-size: 24px;
  }

  .summary .name {
    font-size: 54px;
    font-weight: 500;
    letter-spacing: -0.03em;
    line-height: 1.15;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .bar {
    height: 12px;
    margin: 0.3rem 0;
    background: color-mix(in oklab, var(--task) 18%, transparent);
    border-radius: 6px;
    overflow: hidden;
  }

  .bar div {
    height: 100%;
    background: var(--task);
    border-radius: 6px;
    transition: width 0.4s;
  }

  .facts {
    font-size: 28px;
    color: var(--muted);
  }

  .next {
    font-size: 30px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .next span {
    margin-right: 0.5rem;
    font-size: 20px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--task);
  }

  .task :global(.svelte-flow__resize-control.line) {
    width: 14px;
    border: none;
  }

  :global(.far) header {
    opacity: 0;
    pointer-events: none;
  }

  :global(.far) .summary {
    opacity: 1;
  }
</style>
