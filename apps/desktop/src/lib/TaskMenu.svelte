<script lang="ts">
  import { untrack } from 'svelte'
  import {
    addItem,
    archiveTask,
    closeMenu,
    numeric,
    findTask,
    removeTask,
    setTaskDir,
    setTaskDone,
    taskItems,
    board,
} from './board.svelte'
  import { selectChat } from './chat.svelte'
  import ConfirmButton from './ConfirmButton.svelte'
  import { focus } from './focus'

  let { id }: { id: string } = $props()

  const task = $derived(findTask(id))
  const count = $derived(taskItems(id).length)
  let title = $state('')
  let dir = $state(untrack(() => task?.dir ?? ''))

  function saveDir(event: SubmitEvent) {
    event.preventDefault()
    if (dir.trim() !== (task?.dir ?? '')) setTaskDir(id, dir.trim() || null)
    closeMenu()
  }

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
      <form onsubmit={saveDir}>
        <label>
          Folder
        <input
          bind:value={dir}
          placeholder={board.settings.default_task_dir
            ? `Folder: the default, ${board.settings.default_task_dir}`
            : 'Folder, as a full path'}
          aria-label="Folder"
          title="Where the task's manager runs. Enter saves; changing it clears the task's chat."
        />
        </label>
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
  label {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    font-size: 12px;
    color: var(--muted);
  }

  label input {
    color: var(--text);
  }

  .row {
    display: flex;
    gap: 0.4rem;
  }
</style>
