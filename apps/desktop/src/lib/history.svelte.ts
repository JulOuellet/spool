// The up and down arrows in the chat input walk through the prompts sent in the shown
// conversation, as in a shell.

import type { ChatMessage, Scope } from './api'
import { chat } from './chat.svelte'

// What the user typed, oldest first. A prompt sent several times in a row counts once.
export function prompts(messages: ChatMessage[]): string[] {
  const sent = messages.filter(({ role, body }) => role === 'user' && body).map(({ body }) => body)
  return sent.filter((body, index) => body !== sent[index - 1])
}

const walk = $state({
  scope: null as Scope,
  // How many prompts back the input is: 0 for the draft.
  back: 0,
  // What the input held before the walk began.
  draft: '',
  shown: '',
})

// Whether `text` is a prompt the walk put in the input, not edited since.
export function recalled(text: string): boolean {
  return walk.back > 0 && walk.scope === chat.scope && text === walk.shown
}

// The next walk starts from the newest prompt.
export function forget() {
  walk.back = 0
}

// Handles a key pressed in the input and returns what the input holds after it: another
// prompt when the key walked through the history, else `text` as it was.
export function recall(event: KeyboardEvent, text: string): string {
  const step = event.key === 'ArrowUp' ? 1 : event.key === 'ArrowDown' ? -1 : 0
  const modified = event.shiftKey || event.ctrlKey || event.altKey || event.metaKey
  const box = event.currentTarget as HTMLTextAreaElement
  if (step === 0 || modified || event.isComposing || box.selectionStart !== box.selectionEnd) {
    return text
  }

  const list = prompts(chat.messages)
  const back = walk.scope === chat.scope ? Math.min(walk.back, list.length) : 0
  const next = back + step
  if (next < 0 || next > list.length) return text

  // With the caret where the walk left it, at the end, the up arrow goes on to older
  // prompts instead of climbing the rows of one that has several.
  const walking = step === 1 && recalled(text) && box.selectionStart === text.length
  if (!walking && !onEdgeRow(box, step === 1)) return text

  event.preventDefault()
  if (back === 0) walk.draft = text
  walk.scope = chat.scope
  walk.back = next
  walk.shown = next === 0 ? walk.draft : list[list.length - next]
  return walk.shown
}

const COPIED = [
  'fontFamily',
  'fontSize',
  'fontWeight',
  'fontStyle',
  'lineHeight',
  'letterSpacing',
  'tabSize',
  'paddingLeft',
  'paddingRight',
] as const

// Whether the caret is on the first row of the input as drawn, or on the last one. A
// textarea does not say where it wrapped its lines, so the text is laid out again in a
// hidden element of the same width and font.
function onEdgeRow(box: HTMLTextAreaElement, first: boolean): boolean {
  const caret = box.selectionStart
  const [from, to] = first ? [0, caret] : [caret, box.value.length]
  if (from === to) return true
  if (box.value.slice(from, to).includes('\n')) return false

  const copy = document.createElement('div')
  const style = getComputedStyle(box)
  for (const property of COPIED) copy.style[property] = style[property]
  Object.assign(copy.style, {
    position: 'absolute',
    visibility: 'hidden',
    boxSizing: 'border-box',
    // Without the borders and the scrollbar.
    width: `${box.getBoundingClientRect().width - (box.offsetWidth - box.clientWidth)}px`,
    whiteSpace: 'pre-wrap',
    overflowWrap: 'break-word',
  })
  // A caret between two rows is drawn at the start of the second, where the character
  // after it is.
  const [start, end] = [from, to].map((at) => {
    const mark = document.createElement('span')
    mark.textContent = box.value.charAt(at)
    return mark
  })
  copy.append(
    box.value.slice(0, from),
    start,
    box.value.slice(from + 1, to),
    end,
    box.value.slice(to + 1),
  )
  document.body.append(copy)
  const sameRow = start.offsetTop === end.offsetTop
  copy.remove()
  return sameRow
}
