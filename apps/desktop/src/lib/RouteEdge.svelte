<script lang="ts">
  import { BaseEdge, type EdgeProps } from '@xyflow/svelte'
  import { emphasis } from './board.svelte'
  import type { RouteData } from './layout'

  let { id, source, target, sourceX, sourceY, targetX, targetY, data }: EdgeProps = $props()

  const ARROW = 7

  const route = $derived(data as RouteData)
  const state = $derived(emphasis(source, target))

  // Through each column in between the edge runs straight, in the gap kept for it; from
  // one column to the next it bends.
  const path = $derived.by(() => {
    const start = { x: sourceX, y: sourceY + route.sourceShift }
    const end = { x: targetX - ARROW, y: targetY + route.targetShift }
    const points = [start, ...route.via.map(({ x, y }) => ({ x: sourceX + x, y: sourceY + y })), end]
    let d = `M ${start.x} ${start.y}`
    for (let index = 1; index < points.length; index += 2) {
      const from = points[index - 1]
      const to = points[index]
      const bend = (to.x - from.x) / 2
      d += ` C ${from.x + bend} ${from.y} ${to.x - bend} ${to.y} ${to.x} ${to.y}`
      if (index + 1 < points.length) d += ` L ${points[index + 1].x} ${points[index + 1].y}`
    }
    return d
  })
  const arrow = $derived.by(() => {
    const y = targetY + route.targetShift
    return `M ${targetX} ${y} l ${-ARROW} ${-ARROW / 2} v ${ARROW} z`
  })
</script>

<g class="route {state}" class:satisfied={route.satisfied}>
  <BaseEdge {id} {path} interactionWidth={0} />
  <path class="arrow" d={arrow} />
</g>

<style>
  .route {
    --stroke: var(--edge);
    transition: opacity 0.15s;
  }

  .route.satisfied {
    --stroke: var(--ready);
    opacity: 0.45;
  }

  .route.dim {
    opacity: 0.12;
  }

  .route.lit {
    --stroke: var(--accent);
    opacity: 1;
  }

  .route :global(.svelte-flow__edge-path) {
    stroke: var(--stroke);
    stroke-width: 1.5;
  }

  .route.lit :global(.svelte-flow__edge-path) {
    stroke-width: 2.25;
  }

  .arrow {
    fill: var(--stroke);
  }
</style>
