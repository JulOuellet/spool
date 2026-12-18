<script lang="ts">
  import type { LimitView } from './api'
  import { clockTime, span, usage } from './usage.svelte'

  // Where room is short, only the figure is shown: not the name of its limit or its reset.
  let { brief = false }: { brief?: boolean } = $props()

  // From this percentage on, a limit is shown as nearly used, with its reset time.
  const NEARLY_USED = 80
  // Figures older than this are shown dimmed: spoold could not have them read again.
  const OLD_MS = 15 * 60_000

  function nearlyUsed(limit: LimitView) {
    return !limit.reached && (limit.used ?? 0) >= NEARLY_USED
  }

  function old(limit: LimitView) {
    return age(limit) > OLD_MS
  }

  function age(limit: LimitView) {
    return Math.max(0, usage.now - Date.parse(limit.read_at))
  }

  function resets(limit: LimitView) {
    return limit.resets_at ? `resets ${clockTime(limit.resets_at, usage.now)}` : ''
  }

  function used(limit: LimitView) {
    if (limit.reached) return 'limit reached'
    return limit.used === null ? '–' : `${Math.round(limit.used)}%`
  }

  // How full its meter is, as a percentage.
  function fill(limit: LimitView) {
    return limit.reached ? 100 : Math.min(limit.used ?? 0, 100)
  }

  function describe(limit: LimitView) {
    const used =
      limit.used === null ? 'usage not known since its last reset' : `${Math.round(limit.used)}% used`
    const reset = limit.resets_at
      ? `, ${resets(limit)} (in ${span(Date.parse(limit.resets_at) - usage.now)})`
      : ''
    return `${limit.label} limit of the Claude plan: ${used}${reset}. Read ${span(age(limit))} ago.`
  }

  // The limit the button names: a reached one, else the most used.
  const weight = (limit: LimitView) => (limit.reached ? Infinity : (limit.used ?? -1))
  const worst = $derived(
    usage.limits.reduce<LimitView | undefined>(
      (worst, limit) => (worst && weight(worst) >= weight(limit) ? worst : limit),
      undefined,
    ),
  )
  const pressing = $derived(worst !== undefined && (worst.reached || nearlyUsed(worst)))
</script>

<!-- The button only opens the card, which hovering it or giving it the focus does. -->
<div class="usage">
  <button
    class:nearly={worst && nearlyUsed(worst)}
    class:reached={worst?.reached}
    class:old={worst && old(worst)}
    aria-label="Claude plan usage"
  >
    <span class="name">Plan</span>
    {#if worst}
      <span class="gauges">
        {#each usage.limits as limit (limit.name)}
          <span class="gauge" class:nearly={nearlyUsed(limit)} class:reached={limit.reached}>
            <span style:height="{fill(limit)}%"></span>
          </span>
        {/each}
      </span>
      <span class="worst">
        {brief ? '' : worst.label}
        {used(worst)}{pressing && !brief && worst.resets_at ? ` · ${resets(worst)}` : ''}
      </span>
    {:else}
      <span class="worst">–</span>
    {/if}
  </button>
  <div class="details">
    <div class="popover">
      {#each usage.limits as limit (limit.name)}
        <div
          class="limit"
          class:nearly={nearlyUsed(limit)}
          class:reached={limit.reached}
          class:old={old(limit)}
          title={describe(limit)}
        >
          <span>{limit.label}</span>
          <span class="meter"><span style:width="{fill(limit)}%"></span></span>
          <span class="used">{used(limit)}</span>
          <span class="resets">{resets(limit)}</span>
        </div>
      {:else}
        <span class="unknown">Claude Code has not reported any limit of the Claude plan yet.</span>
      {/each}
    </div>
  </div>
</div>

<style>
  .usage {
    position: relative;
    display: flex;
    font-variant-numeric: tabular-nums;
  }

  /* Quieter than the buttons that do something. */
  button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.3rem 0.7rem;
    font-size: 13px;
    color: var(--muted);
    white-space: nowrap;
    background: var(--surface);
    cursor: default;
  }

  .name {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .gauges {
    display: flex;
    gap: 2px;
  }

  .gauge {
    display: flex;
    align-items: flex-end;
    width: 4px;
    height: 14px;
    overflow: hidden;
    background: var(--border);
    border-radius: 2px;
  }

  .gauge span {
    width: 100%;
    background: var(--muted);
  }

  .gauge.nearly span {
    background: var(--warning);
  }

  .gauge.reached span {
    background: var(--danger);
  }

  .nearly {
    color: var(--warning);
  }

  .reached {
    font-weight: 600;
    color: var(--danger);
  }

  button.nearly {
    border-color: color-mix(in oklab, var(--warning) 60%, transparent);
  }

  button.reached {
    border-color: var(--danger);
  }

  button.old > :not(.name),
  .limit.old {
    opacity: 0.55;
  }

  /* Reaches up to the button, so that the pointer can move onto the card. */
  .details {
    position: absolute;
    top: 100%;
    right: 0;
    z-index: 30;
    display: none;
    padding-top: 6px;
  }

  .usage:hover .details,
  .usage:focus-within .details {
    display: block;
  }

  .popover {
    display: grid;
    grid-template-columns: auto 5rem auto auto;
    gap: 0.45rem 0.7rem;
    align-items: center;
    padding: 0.7rem 0.8rem;
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
  }

  .limit {
    display: grid;
    grid-template-columns: subgrid;
    grid-column: 1 / -1;
    align-items: center;
  }

  .meter {
    height: 5px;
    overflow: hidden;
    background: var(--border);
    border-radius: 3px;
  }

  .meter span {
    display: block;
    height: 100%;
    background: currentColor;
    border-radius: 3px;
  }

  .used {
    color: var(--text);
    text-align: right;
  }

  .nearly .used,
  .reached .used {
    color: inherit;
  }

  .resets {
    font-weight: 400;
    color: var(--muted);
  }

  .unknown {
    grid-column: 1 / -1;
  }
</style>
