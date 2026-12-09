<script lang="ts">
  import { SvelteFlowProvider } from '@xyflow/svelte'
  import Board from './lib/Board.svelte'
  import Chat from './lib/Chat.svelte'
  import { chat } from './lib/chat.svelte'
</script>

<div class="app">
  <main>
    <SvelteFlowProvider>
      <Board />
    </SvelteFlowProvider>
  </main>
  {#if chat.open}
    <Chat />
  {/if}
</div>

<style>
  .app {
    position: relative;
    display: flex;
    height: 100%;
  }

  main {
    flex: 1;
    min-width: 0;
  }
</style>
