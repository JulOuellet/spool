<script lang="ts">
  import { tick } from 'svelte'
  import { answer, chat, newConversation, say } from './chat.svelte'
  import { renderMarkdown } from './markdown'

  let text = $state('')
  let log = $state<HTMLElement>()

  // Keeps the newest message in view.
  $effect(() => {
    chat.messages.length
    chat.draft
    chat.approval
    chat.busy
    tick().then(() => log?.scrollTo({ top: log.scrollHeight }))
  })

  function submit() {
    const body = text.trim()
    if (!body || chat.busy) return
    say(body)
    text = ''
  }

  // Following a link would replace the app itself, so links are shown but not followed.
  function onclick(event: MouseEvent) {
    if ((event.target as Element).closest('a')) event.preventDefault()
  }

  function onkeydown(event: KeyboardEvent) {
    // Enter sends; Shift+Enter starts a new line.
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      submit()
    }
  }
</script>

<aside class="chat">
  <header>
    <span class="name">Manager</span>
    <button onclick={newConversation} disabled={chat.busy || chat.messages.length === 0}>
      New conversation
    </button>
    <button onclick={() => (chat.open = false)} title="Hide the chat" aria-label="Hide the chat">
      ×
    </button>
  </header>

  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="log" bind:this={log} {onclick}>
    {#each chat.messages as message (message.id)}
      {#if message.role === 'tool'}
        <div class="tool" title={message.body}>{message.body}</div>
      {:else if message.role === 'manager'}
        <div class="message markdown">{@html renderMarkdown(message.body)}</div>
      {:else}
        <div class="message user">{message.body}</div>
      {/if}
    {:else}
      {#if !chat.busy}
        <p class="empty">
          Ask the manager what is next, or tell it what came up. It works on the board through
          spool and asks before doing anything else.
        </p>
      {/if}
    {/each}

    {#if chat.draft}
      <div class="message markdown">{@html renderMarkdown(chat.draft)}</div>
    {/if}

    {#if chat.approval}
      <div class="approval">
        <div class="question">The manager wants to run</div>
        <code>{chat.approval.summary}</code>
        <div class="buttons">
          <button class="primary" onclick={() => answer(true)}>Allow</button>
          <button onclick={() => answer(false)}>Deny</button>
        </div>
      </div>
    {:else if chat.busy && !chat.draft}
      <div class="working">Working…</div>
    {/if}

    {#if chat.error}
      <div class="error" role="alert">{chat.error}</div>
    {/if}
  </div>

  <form onsubmit={(event) => (event.preventDefault(), submit())}>
    <textarea
      bind:value={text}
      {onkeydown}
      rows="3"
      placeholder={chat.busy ? 'The manager is working…' : 'Message the manager…'}
      aria-label="Message the manager"
    ></textarea>
  </form>
</aside>

<style>
  .chat {
    flex: 0 0 380px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    font-size: 14px;
    background: var(--surface);
    border-left: 1px solid var(--border);
  }

  header {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.8rem 1rem;
    border-bottom: 1px solid var(--border);
  }

  .name {
    flex: 1;
    font-weight: 600;
  }

  header button {
    padding: 0.15rem 0.6rem;
    font-size: 12px;
  }

  header button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .log {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
    padding: 1rem;
    overflow-y: auto;
  }

  .message {
    max-width: 92%;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .message.user {
    align-self: flex-end;
    white-space: pre-wrap;
    padding: 0.45rem 0.75rem;
    background: var(--raised);
    border-radius: 12px 12px 2px 12px;
  }

  /* The manager's replies are rendered markdown, whose elements Svelte cannot see. */
  .markdown :global(:first-child) {
    margin-top: 0;
  }

  .markdown :global(:last-child) {
    margin-bottom: 0;
  }

  .markdown :global(:is(p, ul, ol, pre, table, blockquote)) {
    margin: 0.5rem 0;
  }

  .markdown :global(:is(ul, ol)) {
    padding-left: 1.3rem;
  }

  .markdown :global(:is(h1, h2, h3, h4)) {
    margin: 0.8rem 0 0.3rem;
    font-size: 1em;
    font-weight: 600;
  }

  .markdown :global(code) {
    padding: 0.05rem 0.3rem;
    font:
      0.88em ui-monospace,
      monospace;
    background: var(--raised);
    border-radius: 4px;
  }

  .markdown :global(pre) {
    padding: 0.6rem 0.7rem;
    overflow-x: auto;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
  }

  .markdown :global(pre code) {
    padding: 0;
    background: none;
  }

  .markdown :global(a) {
    color: var(--accent);
  }

  .markdown :global(blockquote) {
    padding-left: 0.7rem;
    color: var(--muted);
    border-left: 2px solid var(--border);
  }

  .markdown :global(table) {
    display: block;
    overflow-x: auto;
    border-collapse: collapse;
  }

  .markdown :global(:is(th, td)) {
    padding: 0.2rem 0.5rem;
    text-align: left;
    border: 1px solid var(--border);
  }

  /* What the manager did, between what it said. */
  .tool {
    overflow: hidden;
    padding-left: 0.6rem;
    font:
      12px ui-monospace,
      monospace;
    color: var(--muted);
    white-space: nowrap;
    text-overflow: ellipsis;
    border-left: 2px solid var(--border);
  }

  .empty,
  .working {
    margin: 0;
    color: var(--muted);
  }

  .working {
    animation: pulse 1.4s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }

  .approval {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    padding: 0.75rem;
    border: 1px solid var(--warning);
    border-radius: 12px;
  }

  .question {
    font-size: 12px;
    color: var(--warning);
  }

  .approval code {
    font:
      12px ui-monospace,
      monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    gap: 0.5rem;
  }

  .error {
    padding: 0.5rem 0.75rem;
    color: var(--danger);
    border: 1px solid var(--danger);
    border-radius: 10px;
  }

  form {
    padding: 0.8rem 1rem 1rem;
    border-top: 1px solid var(--border);
  }

  textarea {
    box-sizing: border-box;
    width: 100%;
    padding: 0.55rem 0.7rem;
    font: inherit;
    color: inherit;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 10px;
    resize: none;
  }

  textarea::placeholder {
    color: var(--muted);
  }

  textarea:focus {
    outline: none;
    border-color: var(--accent);
  }
</style>
