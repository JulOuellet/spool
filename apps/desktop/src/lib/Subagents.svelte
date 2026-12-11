<script lang="ts">
  // The manager's subagents, one box each: what it is for, for how long it has run and
  // how many tokens it holds. A box opens to show the subagent's latest steps. One that
  // ended says how, then leaves after a moment unless it is open. One that works on an
  // item of the board names it; a click on the name shows the item.
  import type { Subagent } from './api'
  import { findItem, itemId, taskColor, ui } from './board.svelte'
  import ToolCall from './ToolCall.svelte'

  let { subagents }: { subagents: Subagent[] } = $props()

  // How long a box stays once its subagent ended.
  const LINGER_MS = 20_000

  let open = $state<string[]>([])
  // Running times are counted here, from each start, rather than announced by spoold.
  let now = $state(Date.now())
  const any = $derived(subagents.length > 0)

  $effect(() => {
    if (!any) return
    const timer = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(timer)
  })

  const shown = $derived(
    subagents.filter(
      (subagent) =>
        subagent.ended_at === null ||
        open.includes(subagent.id) ||
        now - Date.parse(subagent.ended_at) < LINGER_MS,
    ),
  )

  function toggle(id: string) {
    open = open.includes(id) ? open.filter((other) => other !== id) : [...open, id]
  }

  function elapsed(subagent: Subagent): string {
    const end = subagent.ended_at ? Date.parse(subagent.ended_at) : now
    const seconds = Math.max(0, Math.round((end - Date.parse(subagent.started_at)) / 1000))
    const minutes = Math.floor(seconds / 60)
    if (minutes === 0) return `${seconds}s`
    if (minutes < 60) return `${minutes}m ${String(seconds % 60).padStart(2, '0')}s`
    return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, '0')}m`
  }

  // Managers start a description with the item's id (`#12 Add the endpoint`), which the
  // item's own label already shows.
  function described(subagent: Subagent): string {
    const [id, rest] = subagent.description.match(/^\s*#(\d+)\b[\s:.-]*(.+)/)?.slice(1) ?? []
    return rest && Number(id) === subagent.item_id ? rest : subagent.description
  }

  // The item's id and its title, unless the description says the same.
  function label(subagent: Subagent): string {
    const title = findItem(itemId(subagent.item_id!))?.title
    const same = title?.toLowerCase() === described(subagent).toLowerCase()
    return title && !same ? `#${subagent.item_id} ${title}` : `#${subagent.item_id}`
  }

  const tokens = (count: number) =>
    count < 1000 ? `${count} tokens` : `${(count / 1000).toFixed(1)}k tokens`
</script>

{#if shown.length > 0}
  <div class="subagents">
    {#each shown as subagent (subagent.id)}
      {@const expanded = open.includes(subagent.id)}
      {@const earlier = subagent.tool_uses - subagent.steps.length}
      <div class="subagent {subagent.status}">
        <div class="summary">
          <button
            class="toggle"
            aria-expanded={expanded}
            title={subagent.description}
            onclick={() => toggle(subagent.id)}
          >
            <span class="dot"></span>
            <span class="description">{described(subagent)}</span>
          </button>
          {#if subagent.item_id !== null}
            {@const id = itemId(subagent.item_id)}
            <button
              class="item"
              style:--task={taskColor(findItem(id)?.taskId ?? null)}
              title="Show {label(subagent)} on the board"
              onclick={() => (ui.reveal = id)}
            >
              {label(subagent)}
            </button>
          {/if}
          {#if subagent.status !== 'running'}<span class="status">{subagent.status}</span>{/if}
          <span class="count">{elapsed(subagent)}</span>
          {#if subagent.tokens !== null}<span class="count">{tokens(subagent.tokens)}</span>{/if}
          <span class="chevron">{expanded ? '▾' : '▸'}</span>
        </div>

        {#if expanded}
          <div class="details">
            {#if earlier > 0}
              <p class="note">{earlier} earlier step{earlier === 1 ? '' : 's'}</p>
            {/if}
            {#each subagent.steps as step (step.id)}
              <ToolCall tool={step.tool} summary={step.summary} />
            {/each}
            {#if subagent.last_message}
              <p class="said">{subagent.last_message}</p>
            {:else if subagent.steps.length === 0}
              <p class="note">Nothing to show yet.</p>
            {/if}
          </div>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .subagents {
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    max-height: 45%;
    padding: 0.4rem 1rem 0;
    overflow-y: auto;
  }

  .subagent {
    flex-shrink: 0;
    font-size: 13px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 10px;
  }

  .summary {
    position: relative;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.3rem 0.6rem;
    color: var(--muted);
  }

  .toggle {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0;
    color: inherit;
    text-align: left;
    background: none;
    border: none;
  }

  /* The whole row opens the box, except the item's name, which lies on top. */
  .toggle::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: 10px;
  }

  .item {
    position: relative;
    flex-shrink: 1;
    min-width: 2.5rem;
    max-width: 45%;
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

  .dot {
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--muted);
  }

  .running .dot {
    background: var(--accent);
    animation: pulse 1.4s ease-in-out infinite;
  }

  .finished .dot {
    background: var(--ready);
  }

  .failed .dot {
    background: var(--danger);
  }

  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }

  .description {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--text);
  }

  .status,
  .count,
  .chevron {
    flex-shrink: 0;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .failed .status {
    color: var(--danger);
  }

  .details {
    padding: 0.2rem 0.6rem 0.5rem 1.7rem;
  }

  .note,
  .said {
    margin: 0.2rem 0 0;
    font-size: 12px;
    color: var(--muted);
  }

  .said {
    max-height: 6rem;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--text);
  }

  @media (prefers-reduced-motion: reduce) {
    .running .dot {
      animation: none;
    }
  }
</style>
