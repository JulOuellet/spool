<script lang="ts">
  // A field for a folder's path: typed, or chosen in the system's dialog when the app runs
  // in its Electron shell.
  import { canPickFolder, pickFolder } from './shell'

  let {
    value = $bindable(),
    placeholder = 'A full path',
    label = 'Folder',
    id,
    title,
    autofocus = false,
  }: {
    value: string
    placeholder?: string
    label?: string
    id?: string
    title?: string
    autofocus?: boolean
  } = $props()

  let input: HTMLInputElement
  $effect(() => {
    if (autofocus) input.focus()
  })

  async function browse() {
    const picked = await pickFolder(value.trim() || undefined)
    if (picked) value = picked
    input.focus()
  }
</script>

<div class="folder">
  <input bind:this={input} bind:value {id} {placeholder} {title} aria-label={label} spellcheck="false" />
  {#if canPickFolder}
    <button type="button" onclick={browse} title="Choose the folder in a dialog">Browse…</button>
  {/if}
</div>

<style>
  .folder {
    display: flex;
    gap: 0.4rem;
    min-width: 0;
  }

  .folder input {
    flex: 1;
    box-sizing: border-box;
    min-width: 0;
    padding: 0.45rem 0.6rem;
    font:
      12px ui-monospace,
      monospace;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
  }

  .folder input::placeholder {
    font: 13px 'Geist Variable', system-ui, sans-serif;
    color: var(--muted);
  }

  .folder input:focus {
    outline: none;
    border-color: var(--accent);
  }

  .folder button {
    flex-shrink: 0;
    padding: 0.3rem 0.6rem;
    font-size: 12px;
  }
</style>
