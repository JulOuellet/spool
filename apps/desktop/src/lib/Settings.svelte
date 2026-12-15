<script lang="ts">
  // The settings page, laid over the whole window. One section per subject.
  import { board, saveSettings, ui } from './board.svelte'
  import FolderField from './FolderField.svelte'

  const saved = $derived(board.settings.default_task_dir ?? '')
  // svelte-ignore state_referenced_locally
  let dir = $state(saved)
  const changed = $derived(dir.trim() !== saved)

  const close = () => (ui.settingsOpen = false)

  function submit(event: SubmitEvent) {
    event.preventDefault()
    saveSettings({ default_task_dir: dir.trim() || null })
  }
</script>

<svelte:window onkeydown={(event) => event.key === 'Escape' && close()} />

<div class="page">
  <header>
    <button onclick={close}>← Board</button>
    <h1>Settings</h1>
  </header>

  <div class="sections">
    <section>
      <h2>Folders</h2>
      <form onsubmit={submit}>
        <label for="default-task-dir">Default task folder</label>
        <p>
          The manager of a task runs here unless the task has a folder of its own. Without a
          default, spool keeps an empty folder for each such task. A new chat outside the
          tasks starts here too, unless another folder is chosen for it.
        </p>
        <div class="field">
          <FolderField
            id="default-task-dir"
            bind:value={dir}
            label="Default task folder"
            placeholder="A full path, such as /home/me/code/app"
          />
          <button class="primary" disabled={!changed}>Save</button>
        </div>
        <p class="warning">Changing it clears the chats of the tasks that use it.</p>
      </form>
    </section>
  </div>
</div>

<style>
  .page {
    position: absolute;
    inset: 0;
    z-index: 40;
    display: flex;
    flex-direction: column;
    font-size: 14px;
    background: var(--bg);
  }

  header {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.9rem 1rem;
    border-bottom: 1px solid var(--border);
  }

  h1 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }

  .sections {
    flex: 1;
    width: min(100%, 680px);
    margin: 0 auto;
    padding: 1.5rem 1rem;
    overflow-y: auto;
    box-sizing: border-box;
  }

  section {
    padding-bottom: 1.5rem;
  }

  h2 {
    margin: 0 0 0.9rem;
    padding-bottom: 0.4rem;
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    border-bottom: 1px solid var(--border);
  }

  label {
    font-weight: 600;
  }

  p {
    margin: 0.3rem 0 0.6rem;
    line-height: 1.45;
    color: var(--muted);
  }

  .warning {
    margin: 0.5rem 0 0;
    font-size: 12px;
  }

  .field {
    display: flex;
    gap: 0.5rem;
  }

  .field :global(.folder) {
    flex: 1;
  }

  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
