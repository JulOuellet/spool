<script lang="ts">
  import { Handle, Position, type NodeProps } from '@xyflow/svelte'
  import {
    askAbout,
    findItem,
    itemRequests,
    nearFocus,
    numeric,
    openDependencies,
    queuePosition,
    taskColor,
    ui,
  } from './board.svelte'
  import { workedOn } from './chat.svelte'

  let { id }: NodeProps = $props()

  const item = $derived(findItem(id))
  const waitingOn = $derived(item ? openDependencies(item).length : 0)
  const requests = $derived(itemRequests(id))

  const state = $derived.by(() => {
    if (!item) return { kind: 'todo', label: '' }
    if (item.status === 'done') return { kind: 'done', label: 'done' }
    if (item.status === 'in_progress') return { kind: 'active', label: 'in progress' }
    if (item.status === 'blocked') return { kind: 'waiting', label: 'blocked' }
    if (waitingOn > 0) return { kind: 'waiting', label: `waiting on ${waitingOn}` }
    return { kind: 'ready', label: 'ready' }
  })
</script>

{#if item}
  <div
    class="card {state.kind}"
    class:highlighted={ui.highlighted === id}
    class:selected={ui.selected === id}
    class:apart={!nearFocus(item)}
    onpointerenter={() => (ui.hovered = id)}
    onpointerleave={() => ui.hovered === id && (ui.hovered = null)}
    role="group"
    style:--task={taskColor(item.taskId)}
  >
    <Handle type="target" position={Position.Left} />
    {#if workedOn(numeric(id))}
      <span class="working" title="A subagent is working on it">working</span>
    {/if}
    <div class="title">{item.title}</div>
    <div class="meta">
      <span class="state"><span class="dot"></span>{state.label}</span>
      {#if requests.length > 0}
        <span class="queued" title={requests.map((request) => request.text).join('\n')}>
          {requests.length === 1
            ? `#${queuePosition(requests[0].id)} in queue`
            : `${requests.length} in queue`}
        </span>
      {:else if item.status !== 'done'}
        <button
          class="nodrag"
          title="Put this item in the queue, as something for you to deal with"
          onclick={(event) => (event.stopPropagation(), askAbout(id))}
        >
          Queue →
        </button>
      {/if}
    </div>
    <Handle type="source" position={Position.Right} />
  </div>
{/if}

<style>
  .card {
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 0.55rem 0.7rem;
    background: color-mix(in oklab, var(--task) 7%, var(--raised));
    border: 1px solid var(--border);
    border-radius: 10px;
    font-size: 13px;
    line-height: 1.3;
    cursor: grab;
    transition:
      opacity 0.25s,
      border-color 0.2s,
      box-shadow 0.2s;
  }

  .card:hover {
    border-color: var(--muted);
  }

  .card.active {
    border-color: var(--task);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--task) 25%, transparent);
  }

  .card.done {
    opacity: 0.6;
  }

  .card.done .title {
    text-decoration: line-through;
  }

  .card.waiting {
    border-style: dashed;
  }

  .card.selected {
    border-color: var(--text);
  }

  /* Not linked to the item whose dependencies are being looked at. */
  .card.apart {
    opacity: 0.25;
  }

  .card.highlighted {
    border-color: var(--task);
    box-shadow: 0 0 0 6px color-mix(in oklab, var(--task) 30%, transparent);
  }

  .title {
    font-weight: 500;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  /* Sits on the card's top edge, so that it takes no room from the title. */
  .working {
    position: absolute;
    top: -9px;
    right: 10px;
    padding: 0 0.45rem;
    font-size: 11px;
    color: var(--task);
    background: var(--raised);
    border: 1px solid color-mix(in oklab, var(--task) 50%, transparent);
    border-radius: 999px;
    animation: working 1.4s ease-in-out infinite;
  }

  @keyframes working {
    50% {
      opacity: 0.45;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .working {
      animation: none;
    }
  }

  .meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    color: var(--muted);
  }

  .state {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--muted);
  }

  .ready .dot {
    background: var(--ready);
  }

  .active .dot {
    background: var(--task);
  }

  .queued {
    color: var(--task);
    font-weight: 600;
  }

  button {
    padding: 0 0.4rem;
    font-size: 11px;
    border-radius: 5px;
    opacity: 0;
    transition: opacity 0.15s;
  }

  .card:hover button {
    opacity: 1;
  }

  /* Dragging from the right edge of a card to another card makes that one depend on it. */
  .card :global(.svelte-flow__handle) {
    width: 10px;
    height: 10px;
    background: var(--accent);
    border: 2px solid var(--bg);
    opacity: 0;
    transition: opacity 0.15s;
  }

  .card :global(.svelte-flow__handle.target) {
    pointer-events: none;
  }

  .card:hover :global(.svelte-flow__handle.source),
  .card :global(.svelte-flow__handle.connectingto) {
    opacity: 1;
  }

  :global(.far) .card {
    opacity: 0;
    pointer-events: none;
  }
</style>
