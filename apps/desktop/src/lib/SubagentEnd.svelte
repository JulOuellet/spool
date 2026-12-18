<script lang="ts">
  // The end of one of the manager's subagents, as an entry of the conversation: which
  // one, how it ended and, when opened, what it reported. The report is the children,
  // drawn by the chat like its other messages.
  import type { Snippet } from 'svelte'
  import type { ChatMessage } from './api'
  import { findItem, itemId, taskColor, ui } from './board.svelte'
  import { formatTime } from './dates'
  import { described, itemLabel, modelLabel } from './subagent'

  let { message, hue, children }: { message: ChatMessage; hue?: string; children: Snippet } =
    $props()

  const subagent = $derived(message.subagent!)
  const reported = $derived(message.body !== '')
  let open = $state(false)
</script>

<div class="end {subagent.status}" style:--subagent={hue ?? 'var(--muted)'}>
  <div class="summary">
    <button
      class="toggle"
      disabled={!reported}
      aria-expanded={reported ? open : undefined}
      title="{subagent.description} ({formatTime(message.created_at)})"
      onclick={() => (open = !open)}
    >
      <span class="how">Subagent {subagent.status}</span>
      <span class="description">{described(subagent.description, subagent.item_id)}</span>
    </button>
    {#if subagent.item_id !== null}
      {@const id = itemId(subagent.item_id)}
      {@const label = itemLabel(subagent.description, subagent.item_id)}
      <button
        class="item"
        style:--task={taskColor(findItem(id)?.taskId ?? null)}
        title="Show {label} on the board"
        onclick={() => (ui.reveal = id)}
      >
        {label}
      </button>
    {/if}
    {#if subagent.model}
      <span class="model" title="The model this subagent ran on, {subagent.model}">
        {modelLabel(subagent.model)}
      </span>
    {/if}
    {#if reported}<span class="chevron">{open ? '▾' : '▸'}</span>{/if}
  </div>

  {#if open}
    <div class="report">{@render children()}</div>
  {/if}
</div>

<style>
  /* Not the manager speaking: set apart like another manager's words, in the colour its
     subagent has above the input. */
  .end {
    align-self: stretch;
    font-size: 13px;
    border-left: 2px solid var(--subagent);
    background: color-mix(in oklab, var(--subagent) 7%, transparent);
    border-radius: 2px 10px 10px 2px;
  }

  .summary {
    position: relative;
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    padding: 0.35rem 0.7rem;
    color: var(--muted);
  }

  .toggle {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    padding: 0;
    color: inherit;
    text-align: left;
    background: none;
    border: none;
  }

  .toggle:disabled {
    cursor: default;
  }

  /* The whole row opens the report, except the item's name, which lies on top. */
  .toggle:not(:disabled)::after {
    content: '';
    position: absolute;
    inset: 0;
  }

  .how {
    flex-shrink: 0;
    font-size: 12px;
    font-weight: 600;
  }

  .finished .how {
    color: var(--ready);
  }

  .failed .how {
    color: var(--danger);
  }

  .description {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--text);
  }

  .item {
    position: relative;
    flex-shrink: 1;
    min-width: 2.5rem;
    max-width: 40%;
    padding: 0 0.45rem;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-size: 12px;
    color: var(--task);
    background: none;
    border-color: color-mix(in oklab, var(--task) 50%, transparent);
    border-radius: 999px;
  }

  .item:hover {
    border-color: var(--task);
  }

  /* Above the row's button, for its own tooltip. */
  .model {
    position: relative;
    flex-shrink: 0;
    font-size: 12px;
  }

  .chevron {
    flex-shrink: 0;
    font-size: 11px;
  }

  .report {
    max-height: 24rem;
    padding: 0.45rem 0.7rem 0.5rem;
    overflow-y: auto;
    line-height: 1.45;
    overflow-wrap: anywhere;
    border-top: 1px solid color-mix(in oklab, var(--subagent) 20%, transparent);
  }
</style>
