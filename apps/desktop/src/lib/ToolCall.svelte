<script lang="ts">
  // One thing a manager did or wants to do: a line saying what, with its details when there
  // are any. Changes to files (a diff, a new file) show their first lines straight away
  // and can be expanded; other details (a long command, …) stay closed until asked for.
  import { diffLines } from 'diff'
  import type { ToolCall } from './api'
  import { highlight, languageOf } from './highlight'

  // `hue` is the colour of the subagent the call started, when it started one.
  let {
    tool,
    summary,
    open = false,
    hue,
  }: { tool: ToolCall | null; summary: string; open?: boolean; hue?: string } = $props()

  interface Line {
    sign: '+' | '-' | ' '
    text: string
  }

  interface View {
    label: string
    text: string
    // Shown after the text, such as the size of a change.
    note?: string
    hint?: string
    // Closed until asked for. `wrap` breaks long lines, for commands, where the end
    // matters as much as the start.
    code?: { text: string; language?: string; wrap?: boolean }
    // Shown from the start, cut to the first lines.
    file?: { text: string; language?: string }
    diff?: Line[]
  }

  const text = (value: unknown) => (typeof value === 'string' ? value : '')

  // The last parts of a path, which is what tells files apart at a glance.
  function shortPath(path: string): string {
    const parts = path.split('/')
    return parts.length > 3 ? `…/${parts.slice(-2).join('/')}` : path
  }

  function diff(before: string, after: string): Line[] {
    return diffLines(before, after).flatMap((part) => {
      const sign = part.added ? '+' : part.removed ? '-' : ' '
      const lines = part.value.replace(/\n$/, '').split('\n')
      return lines.map((text) => ({ sign, text }) as Line)
    })
  }

  const count = (lines: Line[], sign: string) => lines.filter((line) => line.sign === sign).length

  const view = $derived.by((): View => {
    if (!tool) return { label: '', text: summary }
    const input = tool.input
    const path = text(input.file_path)

    switch (tool.name) {
      case 'Bash': {
        const command = text(input.command)
        // A one-line command says everything already.
        const long = command.includes('\n') || command.length > 60
        return {
          label: '$',
          text: command,
          hint: text(input.description),
          code: long ? { text: command, language: 'bash', wrap: true } : undefined,
        }
      }
      case 'Edit': {
        const lines = diff(text(input.old_string), text(input.new_string))
        return {
          label: 'Edit',
          text: shortPath(path),
          note: `+${count(lines, '+')} −${count(lines, '-')}`,
          hint: path,
          diff: lines,
        }
      }
      case 'Write': {
        const content = text(input.content)
        return {
          label: 'Write',
          text: shortPath(path),
          note: `${content.replace(/\n$/, '').split('\n').length} lines`,
          hint: path,
          file: { text: content, language: languageOf(path) },
        }
      }
      case 'Read':
        return { label: 'Read', text: shortPath(path), hint: path }
      case 'Grep':
      case 'Glob':
        return { label: 'Search', text: text(input.pattern) }
      case 'Task':
      case 'Agent':
        return {
          label: 'Subagent',
          text: text(input.description),
          code: input.prompt ? { text: text(input.prompt) } : undefined,
        }
      case 'WebSearch':
        return { label: 'Web', text: text(input.query) }
      case 'WebFetch':
        return { label: 'Web', text: text(input.url) }
      default:
        return { label: tool.name, text: summary.replace(`${tool.name} `, '') }
    }
  })

  // How much of a change is shown before it is expanded.
  const PREVIEW_LINES = 8
  // Unchanged lines kept above the first change in a preview.
  const LEAD_LINES = 2

  // svelte-ignore state_referenced_locally
  let expanded = $state(open)

  // What the tool returned. For a change to a file it only matters when it failed: the
  // change itself is already shown.
  const output = $derived(tool?.output?.trim() ?? '')
  const failed = $derived(tool?.failed ?? false)
  const isChange = $derived(view.diff !== undefined || view.file !== undefined)
  const closedOutput = $derived(!isChange && output !== '')
  const canOpen = $derived(view.code !== undefined || closedOutput)

  const fileLines = $derived(view.file?.text.replace(/\n$/, '').split('\n') ?? [])
  const total = $derived(view.diff?.length ?? fileLines.length)
  const hidden = $derived(expanded ? 0 : Math.max(0, total - PREVIEW_LINES))

  // A preview starts just above the first change, not at unchanged lines.
  const shownDiff = $derived.by(() => {
    const lines = view.diff ?? []
    if (expanded || lines.length <= PREVIEW_LINES) return lines
    const firstChange = Math.max(
      0,
      lines.findIndex((line) => line.sign !== ' '),
    )
    const start = Math.min(Math.max(0, firstChange - LEAD_LINES), lines.length - PREVIEW_LINES)
    return lines.slice(start, start + PREVIEW_LINES)
  })
  const shownFile = $derived(
    highlight((expanded ? fileLines : fileLines.slice(0, PREVIEW_LINES)).join('\n'), view.file?.language),
  )
</script>

<div class="call">
  <button
    class="line"
    disabled={!canOpen}
    aria-expanded={canOpen ? expanded : undefined}
    title={view.hint || view.text}
    onclick={() => (expanded = !expanded)}
  >
    {#if view.label}<span class="label" style:color={hue}>{view.label}</span>{/if}
    <span class="text">{view.text}</span>
    {#if view.note}<span class="note">{view.note}</span>{/if}
    {#if failed}<span class="failed">failed</span>{/if}
    {#if canOpen}<span class="chevron">{expanded ? '▾' : '▸'}</span>{/if}
  </button>

  {#if view.diff}
    <pre class="details diff">{#each shownDiff as line}<span
          class:added={line.sign === '+'}
          class:removed={line.sign === '-'}>{line.sign} {line.text}{'\n'}</span
        >{/each}</pre>
  {:else if view.file}
    <pre class="details"><code class="hljs">{@html shownFile}</code></pre>
  {:else if expanded}
    {#if view.code}
      <pre class="details" class:wrap={view.code.wrap}><code class="hljs"
          >{@html highlight(view.code.text, view.code.language)}</code
        ></pre>
    {/if}
    {#if closedOutput}
      <pre class="details output" class:bad={failed}>{output}</pre>
    {/if}
  {/if}

  {#if isChange && total > PREVIEW_LINES}
    <button class="more" onclick={() => (expanded = !expanded)}>
      {expanded ? 'Show less' : `Show ${hidden} more line${hidden === 1 ? '' : 's'}`}
    </button>
  {/if}

  {#if isChange && failed && output}
    <pre class="details output bad">{output}</pre>
  {/if}
</div>

<style>
  .call {
    font:
      12px/1.5 ui-monospace,
      monospace;
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    width: 100%;
    padding: 0.1rem 0;
    font: inherit;
    color: var(--muted);
    text-align: left;
    background: none;
    border: none;
    border-radius: 0;
  }

  .line:disabled {
    cursor: default;
  }

  .line:not(:disabled):hover .text {
    color: var(--text);
  }

  .label {
    flex-shrink: 0;
    color: var(--accent);
  }

  .text {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    transition: color 0.15s;
  }

  .note,
  .chevron {
    flex-shrink: 0;
    opacity: 0.8;
  }

  .details {
    max-height: 22rem;
    margin: 0.3rem 0 0.5rem;
    padding: 0.6rem 0.7rem;
    overflow: auto;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
  }

  .failed {
    flex-shrink: 0;
    color: var(--danger);
  }

  .output {
    max-height: 16rem;
    color: var(--muted);
  }

  .output.bad {
    border-color: color-mix(in oklab, var(--danger) 50%, var(--border));
  }

  /* Joined to the bottom of the box it expands. */
  .more {
    display: block;
    width: 100%;
    margin: -0.5rem 0 0.5rem;
    padding: 0.2rem 0.7rem;
    font: inherit;
    color: var(--muted);
    text-align: left;
    background: var(--bg);
    border: 1px solid var(--border);
    border-top: none;
    border-radius: 0 0 8px 8px;
  }

  .more:hover {
    color: var(--text);
  }

  .call:has(.more) .details {
    border-bottom-style: dashed;
    border-radius: 8px 8px 0 0;
  }

  .details.wrap {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .diff span {
    display: block;
    /* Lines reach the edge of the box even when it scrolls sideways. */
    min-width: max-content;
    margin: 0 -0.7rem;
    padding: 0 0.7rem;
  }

  .diff .added {
    color: var(--ready);
    background: color-mix(in oklab, var(--ready) 12%, transparent);
  }

  .diff .removed {
    color: var(--danger);
    background: color-mix(in oklab, var(--danger) 12%, transparent);
  }
</style>
