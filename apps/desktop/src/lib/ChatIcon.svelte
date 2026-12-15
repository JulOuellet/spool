<script lang="ts">
  // The mark of each kind of chat: a board for the main manager, a diamond for a task's
  // manager, a speech bubble for a standalone chat. Drawn in `--task`, the task's colour.
  export type ChatKind = 'main' | 'task' | 'standalone'

  let { kind }: { kind: ChatKind } = $props()

  const PATHS: Record<ChatKind, string> = {
    main: 'M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM9 9h5v5H9z',
    task: 'M8 1.5 14.5 8 8 14.5 1.5 8z',
    standalone: 'M2.5 3h11v8H7.5l-3 2.5V11h-2z',
  }
</script>

<svg class={kind} viewBox="0 0 16 16" aria-hidden="true"><path d={PATHS[kind]} /></svg>

<style>
  svg {
    flex-shrink: 0;
    width: 12px;
    height: 12px;
    fill: var(--task, currentColor);
  }

  .standalone {
    fill: none;
    stroke: var(--task, currentColor);
    stroke-width: 1.4;
    stroke-linejoin: round;
  }
</style>
