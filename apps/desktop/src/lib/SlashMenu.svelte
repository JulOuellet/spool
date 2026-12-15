<script lang="ts">
  // The list above the chat input while it holds a slash command: the commands of the
  // manager's Claude Code, then, after a command that offers a choice, what to choose from.
  import { api, type CommandView, type CommandsView, type Scope } from './api'
  import { chat, newConversation, say, setEffort, setModel } from './chat.svelte'

  // `quiet`: the text is a prompt recalled from the history, not a command being typed.
  let { text = $bindable(), quiet = false }: { text: string; quiet?: boolean } = $props()

  interface Row {
    label: string
    hint: string
    detail: string
    current: boolean
    // What the input holds once Tab has completed the row.
    completion: string
    pick: () => void
  }

  let offer = $state<CommandsView | null>(null)
  // Whose commands `offer` holds: undefined for nobody's yet.
  let offerOf: Scope | undefined
  let failure = $state('')
  let index = $state(0)
  // Closed with Escape, until the text changes.
  let dismissed = $state(false)
  let list = $state<HTMLElement>()

  // A command is a single line that starts with a slash: a name, then maybe an argument.
  const typed = $derived(text.includes('\n') ? null : /^\/(\S*)(\s+(.*))?$/.exec(text))
  // Nothing can be sent while the manager works.
  const slash = $derived(typed !== null && !chat.busy && !quiet)

  // Asked for each time a command is begun: spoold starts the manager's Claude Code to
  // know, and the commands can change during a conversation.
  $effect(() => {
    if (!slash) return
    const scope = chat.scope
    if (scope !== offerOf) offer = null
    failure = ''
    api.commands(scope).then(
      (view) => {
        if (scope !== chat.scope) return
        offer = view
        offerOf = scope
      },
      (error) => {
        if (scope === chat.scope) failure = error instanceof Error ? error.message : String(error)
      },
    )
  })

  // The commands answered by a request of their own to spoold, with what was picked here,
  // rather than sent as a message.
  const PICKED = ['model', 'effort']
  // Claude Code's word for the level it picks for the model by itself.
  const OWN_LEVEL = 'auto'

  // The reasoning levels of the model the manager runs on. For a model that works at a
  // level but is not among those Claude Code lists, they are the most any model has:
  // spoold refuses the ones it lacks.
  const levels = $derived.by(() => {
    const models = offer?.models ?? []
    const own = models.find(({ value, resolved }) => chat.model === (resolved ?? value))
    if (own || !chat.effort) return own?.efforts ?? []
    return models.reduce<string[]>((most, { efforts }) => (efforts.length > most.length ? efforts : most), [])
  })

  // The entries `query` matches, those that start with it first.
  function ranked<T>(entries: T[], query: string, names: (entry: T) => string[]): T[] {
    const wanted = query.toLowerCase()
    const has = (entry: T, test: (name: string) => boolean) =>
      names(entry).some((name) => test(name.toLowerCase()))
    const starting = entries.filter((entry) => has(entry, (name) => name.startsWith(wanted)))
    const holding = entries.filter(
      (entry) => !starting.includes(entry) && has(entry, (name) => name.includes(wanted)),
    )
    return [...starting, ...holding]
  }

  function run(command: CommandView) {
    if (command.name === 'clear') {
      newConversation()
      text = ''
    } else if (PICKED.includes(command.name) || command.argument_hint) {
      text = `/${command.name} `
    } else {
      say(`/${command.name}`)
      text = ''
    }
  }

  // The command whose argument is being typed.
  const command = $derived(
    typed?.[2] === undefined ? undefined : offer?.commands.find(({ name }) => name === typed[1]),
  )

  const rows = $derived.by((): Row[] => {
    if (!typed || !offer) return []
    const [, name, , argument = ''] = typed
    if (typed[2] === undefined) {
      return ranked(offer.commands, name, (command) => [command.name]).map((command) => ({
        label: `/${command.name}`,
        hint: command.argument_hint,
        detail: command.description,
        current: false,
        completion: `/${command.name} `,
        pick: () => run(command),
      }))
    }
    if (!command) return []
    // The model is not changed by a message: spoold asks Claude Code and remembers the answer.
    if (name === 'model') {
      return ranked(offer.models, argument, (model) => [model.value, model.name]).map((model) => ({
        label: model.name,
        hint: model.value,
        detail: model.description,
        current: model.resolved !== null && model.resolved === chat.model,
        completion: `/model ${model.value}`,
        pick: () => {
          setModel(model.value)
          text = ''
        },
      }))
    }
    // Nor is the reasoning level, whose choices are those of the model.
    if (name === 'effort') {
      if (levels.length === 0) return []
      return ranked([...levels, OWN_LEVEL], argument, (level) => [level]).map((level) => ({
        label: level,
        hint: '',
        detail: level === OWN_LEVEL ? "The model's own level" : '',
        current: level === chat.effort,
        completion: `/effort ${level}`,
        pick: () => {
          setEffort(level === OWN_LEVEL ? null : level)
          text = ''
        },
      }))
    }
    return ranked(command.choices, argument, (choice) => [choice]).map((choice) => ({
      label: choice,
      hint: '',
      detail: '',
      current: false,
      completion: `/${name} ${choice}`,
      pick: () => {
        say(`/${name} ${choice}`)
        text = ''
      },
    }))
  })

  // Shown in place of the rows: why there are none yet, or what the command takes.
  const note = $derived.by(() => {
    if (!offer) return failure || 'Asking the manager for its commands…'
    if (command?.name === 'effort') {
      return levels.length ? '' : 'This model has no reasoning levels to choose from.'
    }
    if (!command?.argument_hint || command.name === 'model' || command.choices.length) return ''
    return `/${command.name} ${command.argument_hint}`
  })

  const open = $derived(slash && !dismissed && (rows.length > 0 || note !== ''))
  const active = $derived(Math.min(index, rows.length - 1))

  $effect(() => {
    text
    index = 0
    dismissed = false
  })

  $effect(() => {
    list?.children[active]?.scrollIntoView({ block: 'nearest' })
  })

  // Gives the list the keys it uses, and says whether it took this one.
  export function onkeydown(event: KeyboardEvent): boolean {
    if (!open) return false
    if (event.key === 'Escape') dismissed = true
    else if (rows.length === 0) return false
    else if (event.key === 'ArrowDown') index = (active + 1) % rows.length
    else if (event.key === 'ArrowUp') index = (active - 1 + rows.length) % rows.length
    else if (event.key === 'Tab') text = rows[active].completion
    else if (event.key === 'Enter' && !event.shiftKey) rows[active].pick()
    else return false
    event.preventDefault()
    return true
  }
</script>

{#if open}
  <div class="menu" role="listbox" aria-label="Commands" bind:this={list}>
    {#each rows as row, i (row.completion)}
      <!-- The pointer must not take the focus from the input, where the typing goes on. -->
      <button
        type="button"
        role="option"
        aria-selected={i === active}
        onpointermove={() => (index = i)}
        onmousedown={(event) => event.preventDefault()}
        onclick={row.pick}
      >
        <span class="label">{row.label}</span>
        {#if row.hint}<span class="hint">{row.hint}</span>{/if}
        <span class="detail" title={row.detail}>{row.detail}</span>
        {#if row.current}<span class="current">current</span>{/if}
      </button>
    {:else}
      <p class="note" class:failed={!offer && failure}>{note}</p>
    {/each}
  </div>
{/if}

<style>
  .menu {
    position: absolute;
    right: 1rem;
    bottom: calc(100% - 0.2rem);
    left: 1rem;
    z-index: 10;
    display: flex;
    flex-direction: column;
    max-height: 16rem;
    padding: 0.3rem;
    overflow-y: auto;
    font-size: 13px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 10px;
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.35);
  }

  button {
    flex-shrink: 0;
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
    padding: 0.3rem 0.55rem;
    text-align: left;
    background: none;
    border-color: transparent;
    border-radius: 6px;
    transition: none;
  }

  button[aria-selected='true'] {
    background: var(--raised);
  }

  .label {
    font-weight: 600;
    white-space: nowrap;
  }

  .hint {
    max-width: 45%;
    overflow: hidden;
    font:
      11px ui-monospace,
      monospace;
    color: var(--muted);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .detail {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--muted);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .current {
    font-size: 11px;
    color: var(--accent);
  }

  .note {
    margin: 0;
    padding: 0.3rem 0.55rem;
    color: var(--muted);
  }

  .note.failed {
    color: var(--danger);
  }
</style>
