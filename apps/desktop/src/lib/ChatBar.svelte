<script lang="ts">
  // The list of chats, each kind with its own mark: the main manager (a board), the
  // manager of each task (a diamond in the task's colour), then the standalone chats (a
  // speech bubble, with their folder). "+" opens a new standalone chat.
  import { standaloneScope, type Scope } from './api'
  import { board, briefDir, numeric } from './board.svelte'
  import { chat, closeChat, selectChat, statusOf } from './chat.svelte'
  import ChatIcon from './ChatIcon.svelte'
  import NewChat from './NewChat.svelte'

  // `wide`: a column with room for titles, rather than a row of pills.
  let { wide = false }: { wide?: boolean } = $props()

  let adding = $state(false)
  const standalones = $derived(chat.chats.filter((standalone) => standalone.closed_at === null))
  const closed = $derived(chat.chats.length - standalones.length)

  // The shown chat's entry is brought into view: the pills scroll once there are many.
  let list: HTMLElement
  $effect(() => {
    chat.scope
    standalones.length
    const shown = list.querySelector('.entry:is([aria-pressed="true"], .selected)')
    shown?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  })
</script>

{#snippet marker(scope: Scope)}
  {@const status = statusOf(scope)}
  {#if status?.asking}
    <span class="dot asking" title="Waiting for your answer"></span>
  {:else if status?.busy}
    <span class="dot" title="Working"></span>
  {:else if status?.unread === 'failed'}
    <span class="dot failed" title="Ran into an error since you last read it"></span>
  {:else if status?.unread}
    <span class="dot unread" title="Finished since you last read it"></span>
  {/if}
{/snippet}

{#snippet add()}
  <button
    class="add"
    onclick={() => (adding = true)}
    title={closed > 0 ? `New chat, or reopen one of ${closed} closed` : 'New chat, in a folder of yours'}
    aria-label="New chat"
  >
    +
  </button>
{/snippet}

<div class="bar" class:wide>
  <nav bind:this={list}>
    <button
      class="entry"
      aria-pressed={chat.scope === null}
      onclick={() => selectChat(null)}
      title="The main manager, which looks after the whole board"
    >
      <ChatIcon kind="main" />
      <span class="label">Manager</span>
      {@render marker(null)}
    </button>

    {#if wide && board.tasks.length > 0}<div class="heading">Task managers</div>{/if}
    {#each board.tasks as task (task.id)}
      {@const scope = numeric(task.id)}
      <button
        class="entry task"
        aria-pressed={chat.scope === scope}
        style:--task="var(--task-{task.color})"
        onclick={() => selectChat(scope)}
        title="The manager of the task {task.key}: {task.title}"
      >
        <ChatIcon kind="task" />
        <span class="label">{task.key}</span>
        {#if wide}<span class="detail">{task.title}</span>{/if}
        {@render marker(scope)}
      </button>
    {/each}

    {#if wide}
      <div class="heading">Chats {@render add()}</div>
    {:else if standalones.length > 0}
      <span class="rule"></span>
    {/if}
    {#each standalones as standalone (standalone.id)}
      {@const scope = standaloneScope(standalone.id)}
      <div class="entry standalone" class:selected={chat.scope === scope}>
        <button
          class="pick"
          aria-pressed={chat.scope === scope}
          onclick={() => selectChat(scope)}
          title="A chat of its own, in {standalone.dir}"
        >
          <ChatIcon kind="standalone" />
          <span class="texts">
            <span class="label">{standalone.name}</span>
            <span class="detail dir">{briefDir(standalone.dir)}</span>
          </span>
          {@render marker(scope)}
        </button>
        <button
          class="close"
          onclick={() => closeChat(standalone.id)}
          title="Close this chat: it stops, and its conversation is kept. “+” reopens it."
          aria-label="Close the chat {standalone.name}"
        >
          ×
        </button>
      </div>
    {/each}
  </nav>
  {#if !wide}{@render add()}{/if}
</div>

{#if adding}
  <NewChat onclose={() => (adding = false)} />
{/if}

<style>
  /* A row of pills under the chat's header; the "+" stays in place while they scroll. */
  .bar {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.6rem 1rem;
    border-bottom: 1px solid var(--border);
  }

  nav {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 0.35rem;
    min-width: 0;
    overflow-x: auto;
  }

  /* A column beside the conversation. */
  .bar.wide {
    flex: 0 0 260px;
    align-items: stretch;
    padding: 0.8rem;
    overflow-y: auto;
    border-right: 1px solid var(--border);
    border-bottom: none;
  }

  .wide nav {
    flex-direction: column;
    align-items: stretch;
    gap: 0.25rem;
    overflow-x: visible;
  }

  .entry {
    --task: var(--text);
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    min-width: 0;
    padding: 0.15rem 0.6rem;
    font-size: 12px;
    color: var(--muted);
    background: transparent;
    border: 1px solid var(--border);
    border-radius: 999px;
  }

  .wide .entry {
    padding: 0.45rem 0.7rem;
    font-size: 13px;
    text-align: left;
    border-color: transparent;
    border-radius: 8px;
  }

  .entry[aria-pressed='true'],
  .entry.selected {
    color: var(--text);
    background: var(--raised);
    border-color: var(--border);
  }

  /* A standalone chat is not a manager: a squarer shape, a dashed edge, no colour. */
  .standalone {
    --task: var(--muted);
    gap: 0.15rem;
    padding-right: 0.25rem;
    border-style: dashed;
    border-radius: 6px;
  }

  .standalone:hover {
    border-color: var(--muted);
  }

  .pick,
  .pick[aria-pressed='true'] {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    min-width: 0;
    padding: 0;
    font-size: inherit;
    color: inherit;
    text-align: left;
    background: none;
    border: none;
  }

  .label {
    font-weight: 600;
    color: var(--task);
    white-space: nowrap;
  }

  .standalone .label {
    max-width: 18ch;
    overflow: hidden;
    color: inherit;
    text-overflow: ellipsis;
  }

  .texts {
    display: flex;
    align-items: baseline;
    gap: 0.4rem;
    min-width: 0;
  }

  .detail {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .dir {
    max-width: 16ch;
    font:
      10.5px ui-monospace,
      monospace;
    color: var(--muted);
  }

  .wide .texts {
    flex: 1;
    flex-direction: column;
    align-items: stretch;
    gap: 0;
  }

  .wide :is(.standalone .label, .dir) {
    max-width: none;
  }

  .close {
    flex-shrink: 0;
    padding: 0 0.3rem;
    font-size: 13px;
    line-height: 1.2;
    color: var(--muted);
    background: none;
    border: none;
    border-radius: 4px;
    opacity: 0;
  }

  .standalone:is(:hover, .selected, :focus-within) .close {
    opacity: 1;
  }

  .close:hover {
    color: var(--text);
    background: var(--border);
  }

  .rule {
    flex-shrink: 0;
    align-self: stretch;
    width: 1px;
    margin: 0.15rem 0.2rem;
    background: var(--border);
  }

  .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 0.8rem;
    padding: 0 0.7rem 0.15rem;
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }

  .add {
    flex-shrink: 0;
    padding: 0 0.5rem;
    font-size: 14px;
    line-height: 1.5;
    color: var(--muted);
    background: transparent;
    border-radius: 999px;
  }

  .add:hover {
    color: var(--text);
  }

  .dot {
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    margin-left: auto;
    border-radius: 50%;
    background: var(--task);
    animation: pulse 1.4s ease-in-out infinite;
  }

  .dot.asking {
    background: var(--warning);
    animation: none;
  }

  .dot.unread {
    background: var(--accent);
    animation: none;
  }

  .dot.failed {
    background: var(--danger);
    animation: none;
  }

  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }
</style>
