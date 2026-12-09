<script lang="ts">
  import { untrack } from 'svelte'
  import {
    closeMenu,
    findItem,
    removeDependency,
    removeItem,
    renameItem,
    setStatus,
    type Status,
  } from './board.svelte'
  import ConfirmButton from './ConfirmButton.svelte'

  let { id }: { id: string } = $props()

  const STATUSES: [Status, string][] = [
    ['todo', 'To do'],
    ['in_progress', 'In progress'],
    ['blocked', 'Blocked'],
    ['done', 'Done'],
  ]

  const item = $derived(findItem(id))
  let title = $state(untrack(() => item?.title ?? ''))

  function rename(event: SubmitEvent) {
    event.preventDefault()
    if (title.trim() && title.trim() !== item?.title) renameItem(id, title.trim())
    closeMenu()
  }
  const dependencies = $derived(item?.dependsOn.map(findItem).filter((dep) => dep !== undefined))
</script>

{#if item}
  <div class="popover">
      <form onsubmit={rename}>
        <input bind:value={title} aria-label="Title" title="Enter saves the new title" required />
      </form>
      <div class="statuses">
        {#each STATUSES as [status, label] (status)}
          <button aria-pressed={item.status === status} onclick={() => setStatus(id, status)}>
            {label}
          </button>
        {/each}
      </div>

      {#each dependencies as dependency (dependency.id)}
        <div class="dependency">
          <span>after <b>{dependency.title}</b></span>
          <button
            onclick={() => removeDependency(id, dependency.id)}
            title="Remove this dependency"
            aria-label="Remove dependency on {dependency.title}"
          >
            ×
          </button>
        </div>
      {/each}

      <div class="bottom">
        <span class="hint">Drag from a card's edge to another card to link them.</span>
        <ConfirmButton
          label="Delete"
          question="Really delete?"
          onconfirm={() => (removeItem(id), closeMenu())}
        />
      </div>
  </div>
{/if}

<style>
  .statuses {
    display: flex;
  }

  .statuses button {
    flex: 1;
    padding: 0.25rem 0.5rem;
    white-space: nowrap;
    border-radius: 0;
  }

  .statuses button + button {
    border-left: none;
  }

  .statuses button:first-child {
    border-radius: 6px 0 0 6px;
  }

  .statuses button:last-child {
    border-radius: 0 6px 6px 0;
  }

  .dependency,
  .bottom {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
  }

  .dependency span {
    overflow: hidden;
    color: var(--muted);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .dependency b {
    font-weight: 500;
    color: var(--text);
  }

  .dependency button {
    padding: 0 0.45rem;
  }

  .hint {
    max-width: 13rem;
    font-size: 11px;
    line-height: 1.3;
    color: var(--muted);
  }
</style>
