<script lang="ts">
  // The dialog behind the "+" of the list of chats: a new standalone chat, and the closed
  // ones, to reopen or to delete for good.
  import { api, type ModelView } from './api'
  import { board, briefDir } from './board.svelte'
  import { chat, createChat, deleteChat, reopenChat } from './chat.svelte'
  import ConfirmButton from './ConfirmButton.svelte'
  import FolderField from './FolderField.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let dir = $state(board.settings.default_task_dir ?? '')
  // Empty leaves the choice to Claude Code.
  let model = $state('')
  let models = $state<ModelView[]>([])
  let failure = $state('')
  let creating = $state(false)
  const closed = $derived(chat.chats.filter((standalone) => standalone.closed_at !== null))

  // A chat that does not exist yet has no Claude Code to ask, so the main manager's says
  // which models there are. Its `default` is what leaving the choice out gives.
  api.commands(null).then(
    (offer) => (models = offer.models.filter((model) => model.value !== 'default')),
    () => {},
  )

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    failure = ''
    creating = true
    try {
      await createChat(dir.trim(), model || null)
      onclose()
    } catch (error) {
      failure = error instanceof Error ? error.message : String(error)
    } finally {
      creating = false
    }
  }

  // A click on the backdrop itself, not one that started in the dialog.
  function dismiss(event: MouseEvent) {
    if (event.target === event.currentTarget) onclose()
  }
</script>

<svelte:window onkeydown={(event) => event.key === 'Escape' && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={dismiss}>
  <div class="dialog" role="dialog" aria-label="New chat">
    <form onsubmit={submit}>
      <h2>New chat</h2>
      <p>A chat outside the tasks: Claude Code in a folder of yours. It is named after the folder.</p>
      <label for="new-chat-dir">Folder</label>
      <FolderField
        id="new-chat-dir"
        bind:value={dir}
        placeholder="A full path, such as /home/me/code/app"
        autofocus
      />
      <label for="new-chat-model">Model</label>
      <select id="new-chat-model" bind:value={model}>
        <option value="">Default (Claude Code's own)</option>
        {#each models as model (model.value)}
          <option value={model.value} title={model.description}>{model.name}</option>
        {/each}
      </select>
      {#if failure}
        <div class="error" role="alert">{failure}</div>
      {/if}
      <div class="buttons">
        <button type="button" onclick={onclose}>Cancel</button>
        <button class="primary" disabled={!dir.trim() || creating}>Create chat</button>
      </div>
    </form>

    {#if closed.length > 0}
      <section>
        <h3>Closed chats</h3>
        {#each closed as standalone (standalone.id)}
          <div class="closed">
            <div class="what">
              <span class="name">{standalone.name}</span>
              <span class="dir" title={standalone.dir}>{briefDir(standalone.dir)}</span>
            </div>
            <button onclick={() => (reopenChat(standalone.id), onclose())}>Reopen</button>
            <ConfirmButton
              label="Delete"
              question="Delete for good?"
              onconfirm={() => deleteChat(standalone.id)}
            />
          </div>
        {/each}
      </section>
    {/if}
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
    gap: 1rem;
    box-sizing: border-box;
    width: min(100%, 440px);
    max-height: 100%;
    padding: 1rem;
    overflow-y: auto;
    font-size: 13px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.45);
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
  }

  h2,
  h3 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  h3 {
    padding-top: 0.9rem;
    font-size: 12px;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    border-top: 1px solid var(--border);
  }

  p {
    margin: 0;
    line-height: 1.45;
    color: var(--muted);
  }

  label {
    margin-top: 0.4rem;
    font-weight: 600;
  }

  select {
    padding: 0.45rem 0.6rem;
    font: inherit;
    color: inherit;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
  }

  select:focus {
    outline: none;
    border-color: var(--accent);
  }

  .error {
    color: var(--danger);
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
    margin-top: 0.6rem;
  }

  button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .closed {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }

  .closed :global(button) {
    flex-shrink: 0;
    padding: 0.15rem 0.6rem;
    font-size: 12px;
  }

  .what {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .name,
  .dir {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .dir {
    font:
      11px ui-monospace,
      monospace;
    color: var(--muted);
  }
</style>
