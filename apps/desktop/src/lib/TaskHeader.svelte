<script lang="ts">
  // The opened task, named across the top of the board: the way back to the list, what
  // the task is and how far along, and what can be done to it. The items are below it.
  import { findTask, taskDir, taskItems, toggleMenu, ui, urgency } from './board.svelte'
  import { describeDue, formatDay } from './dates'
  import ManagerPill from './ManagerPill.svelte'
  import NewTask from './NewTask.svelte'

  let { id, onback }: { id: string; onback: () => void } = $props()

  const task = $derived(findTask(id))
  const items = $derived(taskItems(id))
  const done = $derived(items.filter((item) => item.status === 'done').length)
  const dueText = $derived.by(() => {
    if (task?.done) return 'done'
    return task?.hasDue ? `${formatDay(task.due)} · ${describeDue(task.due)}` : 'no due date'
  })
</script>

{#if task}
  <header class:done={task.done}>
    <button class="back" onclick={onback} title="Back to every task (Esc)" aria-label="All tasks">
      ← <span>All tasks</span>
    </button>
    <div class="identity">
      <div class="name">
        <span class="key">{task.key}</span>
        <h2 title={task.title}>{task.title}</h2>
        <ManagerPill {id} />
      </div>
      <div class="facts">
        <span
          class="progress"
          title={items.length ? `${done} of ${items.length} items done` : 'No items yet'}
        >
          <span class="bar">
            <span style:width="{items.length ? (done / items.length) * 100 : 0}%"></span>
          </span>
          {done}/{items.length}
        </span>
        <span class="due {urgency(task)}">{dueText}</span>
        <span class="dir" title="The folder this task's manager runs in. Change it from the ⋯ menu.">
          {taskDir(task)}
        </span>
      </div>
    </div>
    <div class="add"><NewTask task={id} /></div>
    <button
      class="more"
      aria-expanded={ui.selected === id}
      aria-label="Edit, add items, mark done, archive or delete"
      title="Edit, add items, mark done, archive or delete"
      onclick={(event) => toggleMenu(id, event.currentTarget)}
    >
      ⋯
    </button>
  </header>
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    min-width: 0;
    container-type: inline-size;
    animation: fade-in var(--view-in) var(--ease-out);
  }

  /* A narrow header keeps its room for the task's name. */
  @container (max-width: 520px) {
    .back span,
    .dir {
      display: none;
    }
  }

  header > * {
    flex: none;
  }

  .identity {
    flex: 1;
    min-width: 0;
    padding-left: 0.75rem;
    border-left: 3px solid var(--task);
  }

  .done .identity {
    opacity: 0.6;
  }

  .name {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    white-space: nowrap;
  }

  .key {
    font-size: 14px;
    font-weight: 600;
    color: var(--task);
  }

  h2 {
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: 17px;
    font-weight: 600;
    text-overflow: ellipsis;
  }

  .facts {
    display: flex;
    align-items: center;
    gap: 0.9rem;
    margin-top: 2px;
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
  }

  .facts > * {
    flex: none;
  }

  .progress {
    display: flex;
    align-items: center;
    gap: 7px;
    font-variant-numeric: tabular-nums;
  }

  .bar {
    width: 4.5rem;
    height: 6px;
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
    font-weight: 600;
    color: var(--danger);
  }

  /* The folder is what gives way. */
  .facts .dir {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    font:
      11px ui-monospace,
      monospace;
    text-overflow: ellipsis;
  }

  /* The form opens under the button towards the left: the button is at the right. */
  .add {
    --form-left: auto;
    --form-right: 0;
  }

  .more {
    padding: 0 0.6rem;
    font-size: 16px;
    line-height: 1.6;
  }
</style>
