// What the chat shows of a subagent in more than one place: its box above the input, the
// call that started it and the entry of the conversation that says how it ended.

import type { ChatMessage } from './api'
import { findItem, itemId } from './board.svelte'

// Managers start a description with the item's id (`#12 Add the endpoint`), which the
// item's own label already shows.
export function described(description: string, item: number | null): string {
  const [id, rest] = description.match(/^\s*#(\d+)\b[\s:.-]*(.+)/)?.slice(1) ?? []
  return rest && Number(id) === item ? rest : description
}

// The item's id and its title, unless the description says the same.
export function itemLabel(description: string, item: number): string {
  const title = findItem(itemId(item))?.title
  const same = title?.toLowerCase() === described(description, item).toLowerCase()
  return title && !same ? `#${item} ${title}` : `#${item}`
}

// The colours of the board's tasks, which the subagents of a conversation take in turn.
const HUES = 6

// A colour for each subagent of a conversation, by its id, to tell apart those at work
// together. They are handed out in the order the subagents appear, so a subagent keeps
// its colour and neighbours differ. One the conversation does not name has none.
export function subagentHues(messages: ChatMessage[]): Map<string, string> {
  const hues = new Map<string, string>()
  for (const message of messages) {
    const id = message.started_subagent ?? message.subagent?.id
    if (id && !hues.has(id)) hues.set(id, `var(--task-${(hues.size % HUES) + 1})`)
  }
  return hues
}
