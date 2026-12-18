<script lang="ts">
  import { SvelteFlowProvider } from '@xyflow/svelte'
  import ArchivedTasks from './lib/ArchivedTasks.svelte'
  import Board from './lib/Board.svelte'
  import Chat from './lib/Chat.svelte'
  import { ui } from './lib/board.svelte'
  import { chat } from './lib/chat.svelte'
  import Settings from './lib/Settings.svelte'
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
  {#if ui.settingsOpen}
    <Settings />
  {/if}
  {#if ui.archivedOpen}
    <ArchivedTasks />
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
