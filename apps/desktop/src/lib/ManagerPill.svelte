<script lang="ts">
  // What a task's manager is up to, or left unread in its chat. Nothing when it is at rest.
  // Coloured by `--task`; where room is scarce, the label (`.label`) can be hidden and the
  // padding set with `--pill-padding`, which leaves the dot.
  import { MANAGER_STATES, managerState } from './board.svelte'

  let { id }: { id: string } = $props()

  const state = $derived(managerState(id))
</script>

{#if state}
  <span class="pill {state}" title={MANAGER_STATES[state].title}>
    <span class="label">{MANAGER_STATES[state].label}</span>
  </span>
{/if}

<style>
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: var(--pill-padding, 1px 8px);
    font-size: 12px;
    font-weight: 600;
    color: var(--accent);
    white-space: nowrap;
    border: 1px solid color-mix(in oklab, currentColor 50%, transparent);
    border-radius: 999px;
  }

  .pill::before {
    content: '';
    flex: none;
    width: 6px;
    height: 6px;
    background: currentColor;
    border-radius: 50%;
  }

  .working {
    color: var(--task);
  }

  /* Stepped, not faded: it may stay on for long, and a stepped colour costs no redraw
     in between. */
  .working::before {
    animation: working 1.4s step-end infinite;
  }

  @keyframes working {
    50% {
      background: color-mix(in oklab, var(--task) 30%, transparent);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .working::before {
      animation: none;
    }
  }

  .asking {
    color: var(--bg);
    background: var(--warning);
    border-color: var(--warning);
  }

  .failed {
    color: var(--bg);
    background: var(--danger);
    border-color: var(--danger);
  }
</style>
