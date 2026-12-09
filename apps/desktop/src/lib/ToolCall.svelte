<script lang="ts">
  // One thing a manager did or wants to do: a line saying what, which opens to show the
  // details when there are any (the diff of an edit, the content of a new file, …).
  import { diffLines } from 'diff'
  import type { ToolCall } from './api'
  import { highlight, languageOf } from './highlight'

  let { tool, summary, open = false }: { tool: ToolCall | null; summary: string; open?: boolean } =
    $props()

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
    // `wrap` breaks long lines, for commands, where the end matters as much as the start.
    code?: { html: string; wrap?: boolean }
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
          code: long ? { html: highlight(command, 'bash'), wrap: true } : undefined,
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
          note: `${content.split('\n').length} lines`,
          hint: path,
          code: { html: highlight(content, languageOf(path)) },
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
          code: input.prompt ? { html: highlight(text(input.prompt)) } : undefined,
        }
      case 'WebSearch':
        return { label: 'Web', text: text(input.query) }
      case 'WebFetch':
        return { label: 'Web', text: text(input.url) }
      default:
        return { label: tool.name, text: summary.replace(`${tool.name} `, '') }
    }
  })

  const hasDetails = $derived(view.code !== undefined || view.diff !== undefined)
  // svelte-ignore state_referenced_locally
  let expanded = $state(open)
</script>

<div class="call" class:expanded>
  <button
    class="line"
    disabled={!hasDetails}
    aria-expanded={hasDetails ? expanded : undefined}
    title={view.hint || view.text}
    onclick={() => (expanded = !expanded)}
  >
    {#if view.label}<span class="label">{view.label}</span>{/if}
    <span class="text">{view.text}</span>
    {#if view.note}<span class="note">{view.note}</span>{/if}
    {#if hasDetails}<span class="chevron">{expanded ? '▾' : '▸'}</span>{/if}
  </button>

  {#if expanded && view.diff}
    <pre class="details diff">{#each view.diff as line}<span
          class:added={line.sign === '+'}
          class:removed={line.sign === '-'}>{line.sign} {line.text}{'\n'}</span
        >{/each}</pre>
  {:else if expanded && view.code}
    <pre class="details" class:wrap={view.code.wrap}><code class="hljs">{@html view.code.html}</code></pre>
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
