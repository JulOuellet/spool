<script lang="ts">
  import { untrack } from 'svelte'
  import {
    addItem,
    archiveTask,
    closeMenu,
    editTask,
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
  import FolderField from './FolderField.svelte'
  import { focus } from './focus'
  import type { TaskEdit } from './api'

  let { id }: { id: string } = $props()

  const task = $derived(findTask(id))
  const count = $derived(taskItems(id).length)
  let title = $state('')
  // What the fields started with, to send only what was changed.
  const before = untrack(() => ({
    title: task?.title ?? '',
    ref: task?.ref ?? '',
    link: task?.link ?? '',
    start: task?.start ?? '',
    due: task?.hasDue ? task.due : '',
    dir: task?.dir ?? '',
  }))
  let details = $state({ ...before })

  const changed = $derived(
    Object.entries(details).some(([key, value]) => value.trim() !== before[key as keyof typeof before]),
  )

  function save(event: SubmitEvent) {
    event.preventDefault()
    const now = Object.fromEntries(
      Object.entries(details).map(([key, value]) => [key, value.trim()]),
    ) as typeof before
    const edit: TaskEdit = {}
    if (now.title !== before.title) edit.title = now.title
    if (now.ref !== before.ref) edit.ref = now.ref || null
    if (now.link !== before.link) edit.link = now.link || null
    if (now.start !== before.start && now.start) edit.start_date = now.start
    if (now.due !== before.due) edit.due_date = now.due || null
    if (Object.keys(edit).length > 0) editTask(id, edit)
    if (now.dir !== before.dir) setTaskDir(id, now.dir || null)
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
      <form class="details" onsubmit={save}>
        <label class="title">
          Title
          <input bind:value={details.title} aria-label="Title" required />
        </label>
        <label>
          Ref
          <input bind:value={details.ref} placeholder="None" aria-label="Ref" />
        </label>
        <label class="half">
          Start
          <input type="date" bind:value={details.start} aria-label="Start date" required />
        </label>
        <label class="half">
          Due
          <input type="date" bind:value={details.due} aria-label="Due date" />
        </label>
        <label class="wide">
          Link
          <input bind:value={details.link} placeholder="None" aria-label="Link" />
        </label>
        <label class="wide">
          Folder
        <FolderField
          bind:value={details.dir}
          placeholder={board.settings.default_task_dir
            ? `Folder: the default, ${board.settings.default_task_dir}`
            : 'Folder, as a full path'}
          title="Where the task's manager runs. Changing it clears the task's chat."
        />
        </label>
        <button class="wide" disabled={!changed}>Save</button>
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
  .details {
    display: grid;
    grid-template-columns: 2fr 1fr 1fr 2fr;
    gap: 0.5rem;
    padding-top: 0.6rem;
    border-top: 1px solid var(--border);
  }

  .wide {
    grid-column: 1 / -1;
  }

  .title {
    grid-column: span 3;
  }

  .half {
    grid-column: span 2;
  }

  .details input {
    min-width: 0;
    padding: 0.35rem 0.45rem;
  }

  input[type='date'] {
    color-scheme: dark;
  }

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
