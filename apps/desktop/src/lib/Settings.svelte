<script lang="ts">
  import { board, closeMenu, saveSettings, ui } from './board.svelte'
  import { focus } from './focus'

  // Shares the board's one open menu, so Escape or a click on the canvas closes it.
  const MENU = 'settings'
  const open = $derived(ui.selected === MENU)
  let dir = $state('')

  function toggle() {
    if (open) return closeMenu()
    dir = board.settings.default_task_dir ?? ''
    ui.menuAnchor = null
    ui.selected = MENU
  }

  function submit(event: SubmitEvent) {
    event.preventDefault()
    saveSettings({ default_task_dir: dir.trim() || null })
    closeMenu()
  }
</script>

<div class="settings">
  <button aria-expanded={open} onclick={toggle}>Settings</button>

  {#if open}
    <form class="popover" onsubmit={submit}>
      <label>
        Default task folder
        <input bind:value={dir} placeholder="A full path, such as /home/me/code/app" use:focus />
      </label>
      <p>
        The manager of a task runs here unless the task has a folder of its own. Without a
        default, spool keeps an empty folder for each such task. Changing it clears the chats
        of the tasks that use it.
      </p>
      <div class="buttons">
        <button type="button" onclick={closeMenu}>Cancel</button>
        <button class="primary">Save</button>
      </div>
    </form>
  {/if}
</div>

<style>
  .settings {
    position: relative;
  }

  form {
    position: absolute;
    top: calc(100% + 0.5rem);
    right: 0;
    width: 21rem;
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    font-size: 12px;
    color: var(--muted);
  }

  p {
    margin: 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--muted);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
