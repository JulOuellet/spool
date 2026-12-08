<script lang="ts">
  import type { NodeProps } from '@xyflow/svelte'
  import { addDays, formatDay, today } from './dates'
  import { AXIS_HEIGHT, DAY_WIDTH, dayToX, timelineDays, timelineStart } from './layout'

  const _: NodeProps = $props()

  const weeks = $derived(
    Array.from({ length: Math.ceil(timelineDays() / 7) }, (_, index) =>
      addDays(timelineStart(), index * 7),
    ),
  )
</script>

<div class="axis" style:--day="{DAY_WIDTH}px" style:--header="{AXIS_HEIGHT}px">
  {#each weeks as week (week)}
    <div class="week">{formatDay(week)}</div>
  {/each}
  <div class="today" style:left="{dayToX(today()) + DAY_WIDTH / 2}px"><span>Today</span></div>
</div>

<style>
  .axis {
    position: relative;
    display: flex;
    width: 100%;
    height: 100%;
    background: repeating-linear-gradient(
      to right,
      transparent 0 calc(var(--day) - 1px),
      var(--grid) calc(var(--day) - 1px) var(--day)
    );
  }

  .week {
    flex: 0 0 calc(var(--day) * 7);
    box-sizing: border-box;
    padding: 0.6rem 0.9rem;
    border-left: 3px solid var(--border);
    font-size: 38px;
    font-weight: 500;
    letter-spacing: -0.02em;
    color: var(--muted);
    white-space: nowrap;
  }

  .today {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 4px;
    background: var(--accent);
  }

  .today span {
    position: absolute;
    top: 3.2rem;
    left: 0.8rem;
    font-size: 30px;
    font-weight: 600;
    color: var(--accent);
  }

  /* Day lines are too fine to draw evenly once zoomed out. */
  :global(.far) .axis {
    background: none;
  }
</style>
