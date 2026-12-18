<script lang="ts">
  // The dialog behind the board's "Archived" button: each archived task can be put back on
  // the board or deleted for good.
  import { board, removeTask, reopenTask, ui, type ArchivedTask } from './board.svelte'
  import ConfirmButton from './ConfirmButton.svelte'
  import { formatDay } from './dates'

  const close = () => (ui.archivedOpen = false)

  function facts(task: ArchivedTask): string {
    const items =
      task.itemCount === 0
        ? 'No items'
        : `${task.doneCount} of ${task.itemCount} item${task.itemCount === 1 ? '' : 's'} done`
    const dates = task.hasDue
      ? `${formatDay(task.start)} – ${formatDay(task.due)}`
      : `from ${formatDay(task.start)}`
    return `${items} · ${dates}`
  }

  // Before the board's own handler, which would also move the board on Escape.
  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return
    event.stopPropagation()
    close()
  }

  // A click on the backdrop itself, not one that started in the dialog.
  function dismiss(event: MouseEvent) {
    if (event.target === event.currentTarget) close()
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={dismiss}>
  <div class="dialog" role="dialog" aria-label="Archived tasks">
    <header>
      <h2>Archived tasks</h2>
      <button onclick={close}>Close</button>
    </header>
    {#each board.archived as task (task.id)}
      <div class="task" style:--task="var(--task-{task.color})">
        <div class="what">
          <div class="name" title="{task.key}: {task.title}">
            <span class="key">{task.key}</span>
            {task.title}
          </div>
          <div class="facts">{facts(task)}</div>
        </div>
        <button onclick={() => reopenTask(task.id)} title="Put it back on the board, as an open task">
          Reopen
        </button>
        <ConfirmButton
          label="Delete"
          question={task.itemCount > 0
            ? `Delete with ${task.itemCount} item${task.itemCount === 1 ? '' : 's'}?`
            : 'Delete for good?'}
          onconfirm={() => removeTask(task.id)}
        />
      </div>
    {:else}
      <p>No archived tasks.</p>
    {/each}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 12vh 1rem 1rem;
    background: rgb(0 0 0 / 0.45);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
    box-sizing: border-box;
    width: min(100%, 520px);
    max-height: 100%;
    padding: 1rem;
    overflow-y: auto;
    font-size: 13px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.45);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  p {
    margin: 0;
    color: var(--muted);
  }

  .task {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    padding-left: 0.6rem;
    border-left: 3px solid var(--task);
  }

  .dialog :global(button) {
    flex-shrink: 0;
    padding: 0.15rem 0.6rem;
    font-size: 12px;
  }

  .what {
    flex: 1;
    min-width: 0;
  }

  .name,
  .facts {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .key {
    margin-right: 0.3rem;
    font-weight: 600;
    color: var(--task);
  }

  .facts {
    font-size: 12px;
    color: var(--muted);
  }
</style>
