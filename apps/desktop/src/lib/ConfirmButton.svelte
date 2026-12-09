<script lang="ts">
  // A button for actions that cannot be undone: the first click asks, the second one acts.
  let { label, question, onconfirm }: { label: string; question: string; onconfirm: () => void } =
    $props()

  let asking = $state(false)
</script>

<button
  class:asking
  onclick={() => (asking ? onconfirm() : (asking = true))}
  onblur={() => (asking = false)}
  onmouseleave={() => (asking = false)}
>
  {asking ? question : label}
</button>

<style>
  button {
    color: var(--danger);
  }

  .asking {
    color: var(--bg);
    background: var(--danger);
    border-color: var(--danger);
  }
</style>
