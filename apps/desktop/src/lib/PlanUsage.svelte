<script lang="ts">
  import type { LimitView } from './api'
  import { clockTime, span, usage } from './usage.svelte'

  // From this percentage on, a limit is shown as nearly used, with its reset time.
  const NEARLY_USED = 80
  // Figures older than this are shown dimmed: spoold could not have them read again.
  const OLD_MS = 15 * 60_000

  function nearlyUsed(limit: LimitView) {
    return !limit.reached && (limit.used ?? 0) >= NEARLY_USED
  }

  function age(limit: LimitView) {
    return Math.max(0, usage.now - Date.parse(limit.read_at))
  }

  function resets(limit: LimitView) {
    return limit.resets_at ? `resets ${clockTime(limit.resets_at, usage.now)}` : ''
  }

  function describe(limit: LimitView) {
    const used =
      limit.used === null ? 'usage not known since its last reset' : `${Math.round(limit.used)}% used`
    const reset = limit.resets_at
      ? `, ${resets(limit)} (in ${span(Date.parse(limit.resets_at) - usage.now)})`
      : ''
    return `${limit.label} limit of the Claude plan: ${used}${reset}. Read ${span(age(limit))} ago.`
  }
</script>

<div class="usage" aria-label="Claude plan usage">
  {#each usage.limits as limit (limit.name)}
    <span
      class="limit"
      class:nearly={nearlyUsed(limit)}
      class:reached={limit.reached}
      class:old={age(limit) > OLD_MS}
      title={describe(limit)}
    >
      <span class="label">{limit.label}</span>
      {#if limit.reached}
        limit reached{limit.resets_at ? `, ${resets(limit)}` : ''}
      {:else if limit.used === null}
        –
      {:else}
        <span class="meter"><span style:width="{Math.min(limit.used, 100)}%"></span></span>
        {Math.round(limit.used)}%{nearlyUsed(limit) && limit.resets_at ? `, ${resets(limit)}` : ''}
      {/if}
    </span>
  {:else}
    <span class="limit" title="Claude Code has not reported any limit of the Claude plan yet.">
      Plan usage not known
    </span>
  {/each}
</div>

<style>
  .usage {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.1rem 0.9rem;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }

  .limit {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    white-space: nowrap;
  }

  .limit.old {
    opacity: 0.55;
  }

  .limit.nearly {
    color: var(--warning);
  }

  .limit.reached {
    color: var(--danger);
    font-weight: 600;
  }

  .meter {
    width: 36px;
    height: 4px;
    overflow: hidden;
    background: var(--border);
    border-radius: 2px;
  }

  .meter span {
    display: block;
    height: 100%;
    background: currentColor;
  }
</style>
