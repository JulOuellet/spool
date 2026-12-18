<script lang="ts">
  // The board's add button: a new task, or a new item when a task is being looked at.
  import { ADD_MENU, addItem, addTask, closeMenu, findTask, ui } from './board.svelte'
  import { today } from './dates'
  import { focus } from './focus'
  import FolderField from './FolderField.svelte'

  // The id of the task in view, if any; new items go to it.
  let { task: taskId }: { task: string | null } = $props()
  const task = $derived(taskId ? findTask(taskId) : undefined)
  let itemTitle = $state('')

  // Stays open after adding, so that several items can be typed in a row.
  function submitItem(event: SubmitEvent) {
    event.preventDefault()
    if (task && itemTitle.trim()) addItem(task.id, itemTitle)
    itemTitle = ''
  }

  const blank = () => ({ title: '', ref: '', link: '', dir: '', start: today(), due: '' })

  // Shares the board's one open menu, so Escape or a click on the canvas closes it.
  const open = $derived(ui.selected === ADD_MENU)
  let draft = $state(blank())

  function submit(event: SubmitEvent) {
    event.preventDefault()
    addTask({
      title: draft.title,
      ref: draft.ref || null,
      link: draft.link || null,
      start_date: draft.start || null,
      due_date: draft.due || null,
      dir: draft.dir.trim() || null,
    })
    draft = blank()
    closeMenu()
  }
</script>

<div class="new-task">
  <button class="primary" aria-expanded={open} onclick={() => (open ? closeMenu() : ((ui.menuAnchor = null), (ui.selected = ADD_MENU)))}>
    {task ? '+ Item' : '+ Task'}
  </button>

  {#if open && task}
    <form class="popover" onsubmit={submitItem}>
      <input
        bind:value={itemTitle}
        placeholder="Add an item to {task.key}…"
        aria-label="New item"
        use:focus
      />
    </form>
  {:else if open}
    <form class="popover" onsubmit={submit}>
      <input bind:value={draft.title} placeholder="What is it?" aria-label="Title" required use:focus />
      <input bind:value={draft.ref} placeholder="Ref, such as a Jira key (optional)" aria-label="Ref" />
      <input bind:value={draft.link} placeholder="Link (optional)" aria-label="Link" />
      <FolderField
        bind:value={draft.dir}
        placeholder="Folder, as a full path (optional)"
        title="Where the task's work happens; its manager runs there"
      />
      <div class="dates">
        <label>Starts <input type="date" bind:value={draft.start} /></label>
        <label>Due <input type="date" bind:value={draft.due} min={draft.start} /></label>
      </div>
      <div class="buttons">
        <button type="button" onclick={closeMenu}>Cancel</button>
        <button class="primary">Create task</button>
      </div>
    </form>
  {/if}
</div>

<style>
  .new-task {
    position: relative;
  }

  /* Opens to the right of the button, which is the first of the board's buttons: on a
     narrow board there is no room to its left. Where the button is at the right, the form
     is told to open the other way (`--form-left`, `--form-right`). */
  form {
    position: absolute;
    top: calc(100% + 0.5rem);
    left: var(--form-left, 0);
    right: var(--form-right, auto);
    width: 19rem;
  }

  .dates {
    display: flex;
    gap: 0.5rem;
  }

  label {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    font-size: 12px;
    color: var(--muted);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
