<script lang="ts">
  import {
    addItem,
    archiveTask,
    closeMenu,
    numeric,
    findTask,
    removeTask,
    setTaskDone,
    taskItems,
  } from './board.svelte'
  import { selectChat } from './chat.svelte'
  import ConfirmButton from './ConfirmButton.svelte'
  import { focus } from './focus'

  let { id }: { id: string } = $props()

  const task = $derived(findTask(id))
  const count = $derived(taskItems(id).length)
  let title = $state('')

  // The menu stays open after adding, so that several items can be typed in a row.
  function submit(event: SubmitEvent) {
    event.preventDefault()
    if (title.trim()) addItem(id, title)
    title = ''
  }
</script>

{#if task}
  <div class="popover">
      <form onsubmit={submit}>
        <input bind:value={title} placeholder="Add an item…" aria-label="New item" use:focus />
      </form>
      <div class="row">
      <button onclick={() => (selectChat(numeric(id)), closeMenu())} title="Talk to this task's manager">
        Chat
      </button>
        <button onclick={() => (setTaskDone(id, !task.done), closeMenu())}>
          {task.done ? 'Reopen' : 'Mark done'}
        </button>
        <button onclick={() => (archiveTask(id), closeMenu())} title="Take it off the board, keep it">
          Archive
        </button>
        <ConfirmButton
          label="Delete"
          question={count > 0 ? `Delete with ${count} item${count === 1 ? '' : 's'}?` : 'Really delete?'}
          onconfirm={() => (removeTask(id), closeMenu())}
        />
      </div>
  </div>
{/if}

<style>
  .row {
    display: flex;
    gap: 0.4rem;
  }
</style>
