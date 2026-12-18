<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { board, numeric, shortDir } from './board.svelte'
  import {
    answer,
    chat,
    newConversation,
    renameChat,
    say,
    selectChat,
    setChatShare,
    shownStandalone,
    stop,
    type ChatSize,
  } from './chat.svelte'
  import ChatBar from './ChatBar.svelte'
  import ChatIcon from './ChatIcon.svelte'
  import { Follow } from './follow.svelte'
  import { draft, imagesOf, setImages, setText, textOf } from './drafts.svelte'
  import { focus as focused } from './focus'
  import { forget, recall, recalled } from './history.svelte'
  import {
    IMAGE_TYPES,
    imageUrl,
    MAX_IMAGE_BYTES,
    MAX_IMAGES,
    type ChatMessage,
    type ContextUsage,
  } from './api'
  import { formatTime } from './dates'
  import { renderMarkdown, renderMarkdownOnce } from './markdown'
  import PlanUsage from './PlanUsage.svelte'
  import SlashMenu from './SlashMenu.svelte'
  import { subagentHues } from './subagent'
  import SubagentEnd from './SubagentEnd.svelte'
  import Subagents from './Subagents.svelte'
  import Terminal from './Terminal.svelte'
  import ToolCall from './ToolCall.svelte'

  const SIZES: [ChatSize, string, string][] = [
    ['docked', 'Dock', 'A panel beside the board'],
    ['focus', 'Focus', 'The whole window'],
  ]

  const task = $derived(board.tasks.find((task) => numeric(task.id) === chat.scope))
  // Set when the shown chat is a standalone one, which is Claude Code and no manager.
  const standalone = $derived(shownStandalone())
  const addressee = $derived(standalone ? 'Claude' : 'the manager')
  let renaming = $state(false)

  function rename(name: string) {
    renaming = false
    if (standalone && name.trim() && name.trim() !== standalone.name) {
      renameChat(standalone.id, name)
    }
  }

  // Enter keeps the new name and Escape the old one; both leave the field.
  function onrenamekey(event: KeyboardEvent) {
    const field = event.currentTarget as HTMLInputElement
    if (event.key === 'Escape') field.value = standalone?.name ?? ''
    if (event.key === 'Escape' || event.key === 'Enter') field.blur()
  }
  const focus = $derived(chat.size === 'focus')
  // Where a task manager's folder comes from, when it is not the task's own.
  const dirOrigin = $derived(
    !task || task.dir ? '' : board.settings.default_task_dir ? 'default' : 'kept by spool',
  )

  // The narrowest the docked chat and the board beside it may get.
  const MIN_CHAT = 320
  const MIN_BOARD = 360

  // Dragging the docked chat's left edge changes its share of the window. The pointer is
  // captured, so the moves keep arriving while it is over the board.
  function startResize(event: PointerEvent) {
    const handle = event.currentTarget as HTMLElement
    handle.setPointerCapture(event.pointerId)
    // The chat ends where the window does.
    const right = handle.parentElement!.getBoundingClientRect().right
    const move = (event: PointerEvent) =>
      setChatShare(Math.max(MIN_CHAT, Math.min(right - event.clientX, right - MIN_BOARD)) / right)
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', () => handle.removeEventListener('pointermove', move), {
      once: true,
    })
  }

  // What the manager did between two things it said is shown together, as one block of steps.
  // A reply is what the manager says and does in one go: it starts after a message of
  // someone else, and where a turn nobody asked for starts. Its first entry says when it
  // started and whether it comes straight after another reply.
  type Entry = ({ message: ChatMessage } | { steps: ChatMessage[] }) & {
    id: number
    reply?: { at: string; follows: boolean }
  }
  const own = (message?: ChatMessage) => message?.role === 'manager' || message?.role === 'tool'
  const entries = $derived.by(() => {
    const entries: Entry[] = []
    let previous: ChatMessage | undefined
    for (const message of chat.messages) {
      const last = entries.at(-1)
      const starts = own(message) && (message.starts_turn || !own(previous))
      const reply = starts ? { at: message.created_at, follows: own(previous) } : undefined
      if (message.role !== 'tool') entries.push({ id: message.id, message, reply })
      else if (last && 'steps' in last && !reply) last.steps.push(message)
      else entries.push({ id: message.id, steps: [message], reply })
      previous = message
    }
    return entries
  })
  const hues = $derived(subagentHues(chat.messages))

  const follow = new Follow()
  let menu = $state<SlashMenu>()

  // An emptied input, which is also what sending leaves, ends a walk through the history.
  $effect(() => {
    if (draft.text === '') forget()
  })

  // The newest message is kept in view while the user is at the end of the log.
  $effect(() => {
    chat.messages.length
    chat.draft
    chat.approval
    chat.busy
    tick().then(follow.arrived)
  })

  // The images that go with the next message, as data URLs, and why one was turned away.
  const attached = $derived(draft.images)
  let refusal = $state('')
  let input = $state<HTMLTextAreaElement>()
  let picker = $state<HTMLInputElement>()
  // Whether files are being dragged over the chat.
  let dropping = $state(false)
  const sendable = $derived(draft.text.trim() !== '' || attached.length > 0)

  // The input is as tall as its text, up to the limit in its style.
  $effect(() => {
    draft.text
    if (!input) return
    input.style.height = 'auto'
    input.style.height = `${input.scrollHeight}px`
  })

  // A chat that comes into view is ready to be typed in, after the draft left in it.
  let shown = chat.scope
  $effect(() => {
    if (chat.scope === shown) return
    shown = chat.scope
    renaming = false
    follow.toEnd()
    forget()
    refusal = ''
    input?.focus()
    input?.setSelectionRange(input.value.length, input.value.length)
  })

  // The conversation of a chat that was just chosen fades in once it has been read, and
  // with it what else the reading brings (the folder, the model, the subagents). Nothing
  // of it is shown before: neither the chat that was left nor the words for an empty one.
  // Reloads of the shown chat do not count.
  let awaited = true
  let arriving = $state(false)
  $effect(() => {
    if (chat.loading) {
      awaited = true
      arriving = false
    } else if (awaited) {
      awaited = false
      arriving = untrack(() => chat.mode) === 'chat'
    }
  })

  function dataUrl(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(reader.result as string)
      reader.onerror = () => reject(reader.error)
      reader.readAsDataURL(file)
    })
  }

  async function attach(files: File[]) {
    // Reading a file takes a moment, in which the user may switch to another chat.
    const scope = chat.scope
    refusal = ''
    for (const file of files) {
      if (!IMAGE_TYPES.includes(file.type)) {
        refusal = 'Only PNG, JPEG, GIF and WebP images can be attached.'
      } else if (file.size > MAX_IMAGE_BYTES) {
        refusal = 'An image may be at most 5 MB.'
      } else if (imagesOf(scope).length >= MAX_IMAGES) {
        refusal = `A message may carry at most ${MAX_IMAGES} images.`
      } else {
        const url = await dataUrl(file)
        setImages(scope, [...imagesOf(scope), url])
      }
    }
  }

  // Pasted text has no files and goes into the input as usual.
  function onpaste(event: ClipboardEvent) {
    const files = [...(event.clipboardData?.files ?? [])]
    if (files.length === 0) return
    event.preventDefault()
    attach(files)
  }

  function hasFiles(event: DragEvent) {
    return chat.mode === 'chat' && event.dataTransfer?.types.includes('Files')
  }

  // Without this the browser refuses the drop.
  function ondragover(event: DragEvent) {
    if (!hasFiles(event)) return
    event.preventDefault()
    dropping = true
  }

  // Moving between the chat's own elements also fires this; only leaving the chat counts.
  function ondragleave(event: DragEvent) {
    const section = event.currentTarget as Element
    if (!section.contains(event.relatedTarget as Node | null)) dropping = false
  }

  function ondrop(event: DragEvent) {
    if (!hasFiles(event)) return
    event.preventDefault()
    dropping = false
    attach([...event.dataTransfer!.files])
  }

  function pick() {
    attach([...(picker?.files ?? [])])
    // So that choosing the same file again is noticed.
    if (picker) picker.value = ''
  }

  // From this share of the window on, the context is shown as nearly full.
  const NEARLY_FULL = 0.8
  const contextShare = $derived(chat.context ? chat.context.tokens / chat.context.window : 0)

  // A number of tokens in short: 84k, 1M.
  function short(tokens: number) {
    if (tokens < 1000) return String(tokens)
    if (tokens < 999_500) return `${Math.round(tokens / 1000)}k`
    return `${Number((tokens / 1_000_000).toFixed(1))}M`
  }

  function contextTitle({ tokens, window }: ContextUsage) {
    const exact = (count: number) => count.toLocaleString('en-US')
    const percent = Math.round((tokens / window) * 100)
    return `Context: ${exact(tokens)} of ${exact(window)} tokens (${percent}%). Claude Code summarises the conversation when it is nearly full.`
  }

  // Opens the slash menu on the models.
  function chooseModel() {
    draft.text = '/model '
    input?.focus()
  }

  // Opens the slash menu on the reasoning levels of the model.
  function chooseEffort() {
    draft.text = '/effort '
    input?.focus()
  }

  async function submit() {
    const body = draft.text.trim()
    const images = attached
    if ((!body && images.length === 0) || chat.busy) return
    const scope = chat.scope
    draft.text = ''
    draft.images = []
    refusal = ''
    follow.toEnd()
    // A data URL is `data:<type>;base64,<data>`.
    const sent = await say(
      body,
      images.map((url) => url.slice(url.indexOf(',') + 1)),
    )
    // What spoold did not take goes back to its chat, unless that one has a new draft.
    if (!sent && textOf(scope) === '' && imagesOf(scope).length === 0) {
      setText(scope, body)
      setImages(scope, images)
    }
  }

  // Following a link would replace the app itself, so links are shown but not followed.
  function onclick(event: MouseEvent) {
    if ((event.target as Element).closest('a')) event.preventDefault()
  }

  function onkeydown(event: KeyboardEvent) {
    if (menu?.onkeydown(event)) return
    draft.text = recall(event, draft.text)
    // Enter sends; Shift+Enter starts a new line.
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      submit()
    }
  }
</script>

<aside
  class="chat {chat.size}"
  style:flex-basis={focus ? undefined : `${chat.share * 100}%`}
  style:--min-chat="{MIN_CHAT}px"
  style:--min-board="{MIN_BOARD}px"
>
  {#if focus}
    <ChatBar wide />
  {:else}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="resize" onpointerdown={startResize} title="Drag to resize"></div>
  {/if}

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <section class:arriving {ondragover} {ondragleave} {ondrop}>
    <header>
      <div class="who">
        {#if standalone && renaming}
          <input
            class="rename"
            value={standalone.name}
            onblur={(event) => rename(event.currentTarget.value)}
            onkeydown={onrenamekey}
            aria-label="The name of this chat"
            use:focused
          />
        {:else if standalone}
          <button
            class="name"
            onclick={() => (renaming = true)}
            title="A chat of its own, outside the tasks. Click to rename it."
          >
            <ChatIcon kind="standalone" />
            {#if focus}<span class="kind">Chat</span>{/if}
            <span class="text">{standalone.name}</span>
          </button>
        {:else if task}
          <span class="name" title="The manager of the task {task.key}: {task.title}" style:--task="var(--task-{task.color})">
            <ChatIcon kind="task" />
            {#if focus}<span class="kind">Task manager</span>{/if}
            <span class="text">{task.key} · {task.title}</span>
          </span>
        {:else}
          <span class="name" title="The main manager, which looks after the whole board">
            <ChatIcon kind="main" />
            <span class="text">{focus ? 'Main manager' : 'Manager'}</span>
          </span>
        {/if}
        {#if chat.dir}
          <span class="dir" title="The folder this chat runs in: {chat.dir}">
            {shortDir(chat.dir)}{dirOrigin && ` (${dirOrigin})`}
          </span>
        {/if}
      </div>
      <!-- The board shows it otherwise, which this size covers. -->
      {#if focus}<PlanUsage />{/if}
      <div class="sizes">
        <button
          aria-pressed={chat.mode === 'chat'}
          onclick={() => (chat.mode = 'chat')}
          title="The conversation with the manager"
        >
          Chat
        </button>
        <button
          aria-pressed={chat.mode === 'terminal'}
          onclick={() => (chat.mode = 'terminal')}
          title="A shell in this manager's folder"
        >
          Terminal
        </button>
      </div>
      <div class="sizes">
        {#each SIZES as [size, label, hint] (size)}
          <button aria-pressed={chat.size === size} onclick={() => (chat.size = size)} title={hint}>
            {label}
          </button>
        {/each}
      </div>
      <button
        onclick={newConversation}
        disabled={chat.mode === 'terminal' || chat.busy || chat.messages.length === 0}
        title="Clear this chat: the manager starts over with no memory of the conversation"
      >
        Clear
      </button>
      <button onclick={() => (chat.open = false)} title="Hide the chat" aria-label="Hide the chat">
        ×
      </button>
    </header>

    {#if !focus}
      <ChatBar />
    {/if}

    {#if chat.mode === 'terminal'}
      {#key chat.scope}
        <Terminal scope={chat.scope} />
      {/key}
    {:else}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div
      class="log"
      use:follow.watch
      {onclick}
      onanimationend={(event) => event.target === event.currentTarget && (arriving = false)}
    >
      {#each entries as entry (entry.id)}
        {#if entry.reply}
          <div class="reply" class:follows={entry.reply.follows}>
            <time datetime={entry.reply.at}>{formatTime(entry.reply.at)}</time>
          </div>
        {/if}
        {#if 'steps' in entry}
          <div class="steps">
            {#each entry.steps as step (step.id)}
              <ToolCall
                tool={step.tool}
                summary={step.body}
                hue={hues.get(step.started_subagent ?? '')}
              />
            {/each}
          </div>
        {:else if entry.message.role === 'subagent' && entry.message.subagent}
          <SubagentEnd message={entry.message} hue={hues.get(entry.message.subagent.id)}>
            <div class="markdown">{@html renderMarkdownOnce(entry.message.body)}</div>
          </SubagentEnd>
        {:else if entry.message.role === 'manager'}
          <div class="message markdown">{@html renderMarkdownOnce(entry.message.body)}</div>
        {:else if entry.message.role === 'peer'}
          {@const from = board.tasks.find((task) => numeric(task.id) === entry.message.from_task)}
          <div class="message peer" style:--task={from ? `var(--task-${from.color})` : 'var(--accent)'}>
            {#if from}
              <button class="from" onclick={() => selectChat(numeric(from.id))} title="Open this chat">
                {from.key}'s manager
              </button>
            {:else if task}
              <button class="from" onclick={() => selectChat(null)} title="Open this chat">
                Main manager
              </button>
            {:else}
              <span class="from">The manager of a deleted task</span>
            {/if}
            <div class="markdown">{@html renderMarkdownOnce(entry.message.body)}</div>
          </div>
        {:else if entry.message.role === 'queue'}
          <div class="message peer queue">
            <span class="from" title="You handled a queue item this manager raised">Queue</span>
            <div class="text">{entry.message.body}</div>
          </div>
        {:else}
          <div class="message user" title={formatTime(entry.message.created_at)}>
            {#each entry.message.images as id (id)}
              <img src={imageUrl(id)} alt="Attached to this message" onload={follow.keep} />
            {/each}
            {#if entry.message.body}<div class="text">{entry.message.body}</div>{/if}
          </div>
        {/if}
      {:else}
        {#if !chat.busy && !chat.loading}
          <p class="empty">
            {#if standalone}
              A chat of its own, outside the tasks: Claude Code in {shortDir(standalone.dir)}.
              It can read the board, and reach you through the queue.
            {:else if task}
              This is the manager of {task.key}. It works in the task's folder, hands each item
              to a subagent and keeps the board current.
            {:else}
              Ask the manager what is next, or tell it what came up. It looks after the whole
              board; each task has its own manager for the work itself.
            {/if}
          </p>
        {/if}
      {/each}

      {#if chat.draft}
        <div class="message markdown">{@html renderMarkdown(chat.draft)}</div>
      {/if}

      {#if chat.approval}
        <div class="approval">
          <div class="question">{standalone ? 'Claude' : 'The manager'} asks to do this</div>
          <ToolCall tool={chat.approval.tool} summary={chat.approval.summary} open />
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

    {#if !follow.following}
      <div class="jump">
        <button
          class:missed={follow.missed}
          onclick={follow.toEnd}
          title={follow.missed ? 'Jump to what is new' : 'Jump to the end'}
          aria-label="Jump to the end of the conversation"
        >
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5.5 12.5 12 19l6.5-6.5" /></svg>
        </button>
      </div>
    {/if}

    <Subagents subagents={chat.subagents} {hues} model={chat.model} />

    <form onsubmit={(event) => (event.preventDefault(), submit())}>
      <SlashMenu bind:this={menu} bind:text={draft.text} quiet={recalled(draft.text)} />
      <div class="composer" class:dropping>
        {#if attached.length > 0}
          <div class="attached">
            {#each attached as url, index}
              <div class="thumb">
                <img src={url} alt="Attached image {index + 1}" />
                <button
                  type="button"
                  onclick={() => (draft.images = attached.filter((_, at) => at !== index))}
                  title="Remove this image"
                  aria-label="Remove image {index + 1}"
                >
                  ×
                </button>
              </div>
            {/each}
          </div>
        {/if}
        {#if refusal}
          <div class="refusal" role="alert">{refusal}</div>
        {/if}
        <textarea
          bind:this={input}
          bind:value={draft.text}
          {onkeydown}
          {onpaste}
          rows="1"
          placeholder={dropping
            ? 'Drop the images here'
            : chat.busy
              ? (standalone ? 'Claude' : 'The manager') + ' is working…'
              : `Message ${addressee}…`}
          aria-label="Message {addressee}"
        ></textarea>
        <div class="bar">
          <button
            type="button"
            class="tool"
            onclick={() => picker?.click()}
            title="Attach images (or paste or drop them)"
            aria-label="Attach images"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M21 11.5 12.5 20a5.5 5.5 0 0 1-7.8-7.8l8.5-8.5a3.7 3.7 0 0 1 5.2 5.2L10 17.3a1.8 1.8 0 0 1-2.6-2.6L15 7" />
            </svg>
          </button>
          <input
            bind:this={picker}
            type="file"
            accept={IMAGE_TYPES.join(',')}
            multiple
            hidden
            onchange={pick}
          />
          {#if chat.model}
            <button
              type="button"
              class="tool model-choice"
              onclick={chooseModel}
              disabled={chat.busy}
              title="The model this manager runs on, {chat.model}; click to change it"
            >
              {chat.model}
            </button>
          {/if}
          {#if chat.effort}
            <button
              type="button"
              class="tool effort-choice"
              onclick={chooseEffort}
              disabled={chat.busy}
              title="The reasoning level this manager works at; click to change it"
            >
              {chat.effort}
            </button>
          {/if}
          {#if chat.context}
            <span
              class="context"
              class:nearly-full={contextShare >= NEARLY_FULL}
              title={contextTitle(chat.context)}
            >
              {short(chat.context.tokens)} / {short(chat.context.window)}
            </span>
          {/if}
          <span class="hint">Enter to send · Shift+Enter for a new line</span>
          {#if chat.busy}
            <button
              type="button"
              class="send stop"
              onclick={stop}
              title="Interrupt the manager"
              aria-label="Interrupt the manager"
            >
              <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2" /></svg>
            </button>
          {:else}
            <button class="send" disabled={!sendable} title="Send" aria-label="Send">
              <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 19V5M5.5 11.5 12 5l6.5 6.5" /></svg>
            </button>
          {/if}
        </div>
      </div>
    </form>
    {/if}
  </section>
</aside>

<style>
  .chat {
    position: relative;
    flex: 0 0 50%;
    display: flex;
    /* In a window too narrow for both, the chat keeps its width and the board gives way. */
    max-width: calc(100% - var(--min-board));
    min-width: var(--min-chat);
    min-height: 0;
    font-size: 14px;
    background: var(--surface);
    border-left: 1px solid var(--border);
  }

  /* Laid over the board, which stays in place underneath and keeps its view. */
  .chat.focus {
    position: absolute;
    inset: 0;
    z-index: 30;
    max-width: none;
    min-width: 0;
    border-left: none;
  }

  /* A strip over the left border, wider than it looks so that it is easy to grab. */
  .resize {
    position: absolute;
    top: 0;
    bottom: 0;
    left: -4px;
    z-index: 5;
    width: 8px;
    cursor: col-resize;
    touch-action: none;
  }

  .resize:hover,
  .resize:active {
    background: color-mix(in oklab, var(--accent) 45%, transparent);
  }

  section {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  /* In focus the conversation keeps a readable width in the middle of the window. */
  .focus :is(.log, form) {
    width: min(100%, 820px);
    margin: 0 auto;
    box-sizing: border-box;
  }

  .sizes {
    display: flex;
  }

  .sizes button {
    border-radius: 0;
  }

  .sizes button + button {
    border-left: none;
  }

  .sizes button:first-child {
    border-radius: 6px 0 0 6px;
  }

  .sizes button:last-child {
    border-radius: 0 6px 6px 0;
  }

  header {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.8rem 1rem;
    border-bottom: 1px solid var(--border);
  }

  .who {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .dir {
    overflow: hidden;
    font:
      11px ui-monospace,
      monospace;
    color: var(--muted);
    /* Shown whole, on a second line if need be: the end of a path is what tells folders apart. */
    overflow-wrap: anywhere;
  }

  /* The mark of the kind of chat, as in the list of chats, then its name. */
  .name {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    min-width: 0;
    font-weight: 600;
  }

  .name .text {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  /* The kind in words, where there is room for it. */
  .kind {
    flex-shrink: 0;
    font-size: 10.5px;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }

  /* A standalone chat's name is a button that turns into a field. */
  header button.name {
    align-self: flex-start;
    max-width: 100%;
    padding: 0;
    font-size: inherit;
    background: none;
    border: none;
  }

  header button.name:hover .text {
    text-decoration: underline dotted var(--muted);
  }

  .rename {
    padding: 0.05rem 0.4rem;
    font: inherit;
    font-weight: 600;
    color: inherit;
    background: var(--bg);
    border: 1px solid var(--accent);
    border-radius: 6px;
    outline: none;
  }

  header button {
    flex-shrink: 0;
  }

  header button {
    padding: 0.15rem 0.6rem;
    font-size: 12px;
  }

  header button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .arriving :is(.log, .dir, .model-choice, .effort-choice, .context),
  .arriving :global(.subagents) {
    animation: fade-in var(--chat-in) var(--ease-out);
  }

  .log {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 0.7rem;
    padding: 1rem;
    overflow-y: auto;
  }

  /* Takes no room: its button lies over the end of the log. */
  .jump {
    position: relative;
    display: flex;
    justify-content: center;
    align-items: flex-end;
    height: 0;
  }

  .jump button {
    position: relative;
    width: 30px;
    height: 30px;
    margin-bottom: 0.6rem;
    padding: 0;
    display: grid;
    place-items: center;
    color: var(--text);
    background: var(--raised);
    border: 1px solid var(--border);
    border-radius: 50%;
    box-shadow: 0 2px 8px rgb(0 0 0 / 0.35);
    animation: arrive 0.2s ease-out;
  }

  .jump button:hover {
    border-color: var(--muted);
  }

  .jump button.missed::after {
    content: '';
    position: absolute;
    top: -2px;
    right: -2px;
    width: 9px;
    height: 9px;
    background: var(--accent);
    border: 2px solid var(--surface);
    border-radius: 50%;
  }

  .message {
    max-width: 92%;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .message.user {
    align-self: flex-end;
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    padding: 0.45rem 0.75rem;
    background: var(--raised);
    border-radius: 12px 12px 2px 12px;
  }

  .message.user .text {
    flex-basis: 100%;
    white-space: pre-wrap;
  }

  .message.user img {
    max-width: 100%;
    max-height: 240px;
    border-radius: 6px;
  }

  /* Another manager speaking, as in a group chat. */
  .message.peer {
    padding: 0.45rem 0.75rem;
    border-left: 2px solid var(--task);
    background: color-mix(in oklab, var(--task) 8%, transparent);
    border-radius: 2px 12px 12px 2px;
  }

  /* The user speaking through the queue: on the user's side, but not something they typed. */
  .message.queue {
    --task: var(--muted);
    align-self: flex-end;
  }

  .message.queue .text {
    white-space: pre-wrap;
  }

  .from {
    display: block;
    margin-bottom: 0.2rem;
    padding: 0;
    font-size: 0.8em;
    font-weight: 600;
    color: var(--task);
    background: none;
    border: none;
  }

  button.from:hover {
    text-decoration: underline;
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
  .steps {
    min-width: 0;
    padding-left: 0.7rem;
    border-left: 2px solid var(--border);
  }

  /* Where a reply of the manager starts, with its time. A line sets it apart from the
     reply right above, when that is what comes before. */
  .reply {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    margin-bottom: -0.45rem;
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }

  .reply.follows {
    margin-top: 0.4rem;
  }

  .reply.follows::after {
    content: '';
    flex: 1;
    height: 1px;
    background: var(--border);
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
    position: relative;
    padding: 0.4rem 1rem 1rem;
  }

  /* The input and its controls, as one card that lights up when typed in. */
  .composer {
    display: flex;
    flex-direction: column;
    padding: 0.6rem 0.6rem 0.5rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 18px;
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.25);
    transition:
      border-color 0.2s,
      box-shadow 0.2s,
      background 0.2s;
  }

  .composer:focus-within {
    border-color: color-mix(in oklab, var(--accent) 60%, var(--border));
    box-shadow:
      0 6px 24px rgb(0 0 0 / 0.25),
      0 0 0 3px color-mix(in oklab, var(--accent) 16%, transparent);
  }

  .composer.dropping {
    background: color-mix(in oklab, var(--accent) 8%, var(--surface));
    border-style: dashed;
    border-color: var(--accent);
  }

  .attached {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    padding: 0.2rem 0.3rem 0.5rem;
  }

  .thumb {
    position: relative;
    animation: arrive 0.2s ease-out;
  }

  .thumb img {
    display: block;
    width: 64px;
    height: 64px;
    object-fit: cover;
    border: 1px solid var(--border);
    border-radius: 10px;
  }

  .thumb button {
    position: absolute;
    top: -6px;
    right: -6px;
    width: 18px;
    height: 18px;
    padding: 0;
    font-size: 12px;
    line-height: 1;
    border-radius: 50%;
  }

  .refusal {
    padding: 0 0.4rem 0.4rem;
    font-size: 12px;
    color: var(--danger);
  }

  textarea {
    box-sizing: border-box;
    max-height: 33vh;
    padding: 0.3rem 0.4rem;
    font: inherit;
    color: inherit;
    background: none;
    border: none;
    outline: none;
    resize: none;
  }

  textarea::placeholder {
    color: var(--muted);
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 0.3rem;
    margin-top: 0.3rem;
  }

  .bar svg,
  .jump svg {
    display: block;
    width: 16px;
    height: 16px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .tool {
    padding: 0.3rem;
    color: var(--muted);
    background: none;
    border-color: transparent;
    border-radius: 8px;
  }

  .tool:hover:not(:disabled) {
    color: var(--text);
    background: var(--raised);
    border-color: transparent;
  }

  .model-choice,
  .effort-choice {
    padding: 0.15rem 0.5rem;
    font-size: 12px;
    white-space: nowrap;
  }

  /* The model's name gives way first in a narrow panel. */
  .model-choice {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .effort-choice {
    flex-shrink: 0;
  }

  .context {
    flex-shrink: 0;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    color: var(--muted);
  }

  .context.nearly-full {
    color: var(--warning);
  }

  .hint {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: 11px;
    text-align: right;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--muted);
    opacity: 0;
    transition: opacity 0.2s;
  }

  .composer:focus-within .hint {
    opacity: 0.8;
  }

  .send {
    flex-shrink: 0;
    width: 30px;
    height: 30px;
    margin-left: 0.3rem;
    padding: 0;
    display: grid;
    place-items: center;
    color: var(--bg);
    background: var(--text);
    border: none;
    border-radius: 50%;
    transition:
      transform 0.15s,
      opacity 0.2s,
      background 0.2s;
  }

  .send:hover:not(:disabled) {
    transform: scale(1.08);
  }

  .send:active:not(:disabled) {
    transform: scale(0.94);
  }

  .send:disabled {
    opacity: 0.3;
    cursor: default;
  }

  .send.stop {
    background: var(--danger);
    animation: arrive 0.2s ease-out;
  }

  .send.stop svg {
    fill: currentColor;
    stroke: none;
  }

  /* What is new in the conversation eases in. */
  .message,
  .steps,
  .approval {
    animation: arrive 0.25s ease-out;
  }

  @keyframes arrive {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .message,
    .steps,
    .approval,
    .thumb,
    .jump button,
    .send.stop {
      animation: none;
    }
  }
</style>
