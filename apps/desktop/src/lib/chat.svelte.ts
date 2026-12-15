// The conversations with the managers, kept current through spoold's event stream. One
// is shown at a time: the root manager's, or one task's manager's.

import {
  api,
  type Approval,
  type ChatMessage,
  type ContextUsage,
  type ManagerStatus,
  type Subagent,
} from './api'
import { coalesced } from './coalesce'

// Docked: a panel beside the board, as wide as the user made it. Focus: the whole window.
export type ChatSize = 'docked' | 'focus'

const WIDTH_KEY = 'spool.chat.width'
const DEFAULT_WIDTH = 400

const blank = () => ({
  // The folder the manager runs in.
  dir: '',
  messages: [] as ChatMessage[],
  // Whether the manager is working on a reply.
  busy: false,
  // The part of the reply written so far.
  draft: '',
  approval: null as Approval | null,
  error: null as string | null,
  model: null as string | null,
  // The reasoning level the manager works at.
  effort: null as string | null,
  context: null as ContextUsage | null,
  subagents: [] as Subagent[],
})

export const chat = $state({
  // Whose conversation is shown: a task's id, or null for the root manager.
  task: null as number | null,
  ...blank(),
  // What every manager is doing and which chats are unread, for the markers on chats and
  // tasks.
  statuses: [] as ManagerStatus[],
  open: true,
  // What the panel shows: the conversation with the manager, or a shell in its folder.
  mode: 'chat' as 'chat' | 'terminal',
  size: 'docked' as ChatSize,
  // Of the docked panel, in pixels; remembered between visits.
  width: Number(localStorage.getItem(WIDTH_KEY)) || DEFAULT_WIDTH,
  // Counts the times a chat was chosen; the board moves to its task each time.
  selections: 0,
  // Whether the window has the user's attention: visible and focused.
  attended: attended(),
})

function attended(): boolean {
  return document.visibilityState === 'visible' && document.hasFocus()
}

const attend = () => (chat.attended = attended())
window.addEventListener('focus', attend)
window.addEventListener('blur', attend)
document.addEventListener('visibilitychange', attend)

// A chat is unread from the moment its manager finishes until the user reads it. spoold
// keeps the mark and cannot know which chat is in front of the user, so it is told: when
// the shown conversation has a mark, be it new or from before the chat was opened, the
// panel showed the terminal or the window was away.
$effect.root(() => {
  $effect(() => {
    const reading = chat.open && chat.mode === 'chat' && chat.attended
    const status = reading ? statusOf(chat.task) : undefined
    if (!status?.unread) return
    // Gone at once here; spoold's answer would only come with the next reload.
    status.unread = null
    api.seen(chat.task).catch(() => {})
  })
})

// How often the shown conversation is reloaded while its manager keeps announcing changes.
// Each reload reads the whole conversation, and several a second hold up typing.
const RELOAD_MS = 1000
let lastReload = -Infinity
let reloadTimer: ReturnType<typeof setTimeout> | undefined
// The chat whose manager was last asked for its model, which a manager that never ran
// does not know: undefined for none yet.
let askedModelOf: number | null | undefined

// Called when the conversation of `taskId` changed (null for the root manager). The shown
// one is reloaded at once after a quiet moment; changes that follow closely share a reload.
export function refreshChat(taskId: number | null) {
  refreshStatuses()
  if (taskId !== chat.task) return
  const wait = lastReload + RELOAD_MS - performance.now()
  if (wait <= 0) reloadShown()
  else reloadTimer ??= setTimeout(reloadShown, wait)
}

function reloadShown() {
  clearTimeout(reloadTimer)
  reloadTimer = undefined
  lastReload = performance.now()
  refreshShown()
}

const refreshShown = coalesced(async () => {
  const taskId = chat.task
  try {
    const view = await api.chat(taskId)
    // The user may have switched to another chat while this was loading.
    if (taskId !== chat.task) return
    pendingDraft = ''
    Object.assign(chat, { ...view, messages: merged(chat.messages, view.messages) })
    if (view.model === null && askedModelOf !== taskId) {
      askedModelOf = taskId
      // Listing the commands starts the manager's Claude Code, which tells spoold its
      // model. No model is reached, and spoold announces the answer.
      api.commands(taskId).catch(() => {})
    }
  } catch {
    // The board already reports that spoold cannot be reached.
  }
})

// Messages already on screen are kept as the same objects, so that only new ones, and
// tool calls spoold has learned more of (the output, the subagent it started), are rendered.
function merged(shown: ChatMessage[], fresh: ChatMessage[]): ChatMessage[] {
  const known = new Map(shown.map((message) => [message.id, message]))
  return fresh.map((message) => {
    const old = known.get(message.id)
    const same =
      old &&
      old.tool?.output === message.tool?.output &&
      old.tool?.failed === message.tool?.failed &&
      old.started_subagent === message.started_subagent
    return same ? old : message
  })
}

const refreshStatuses = coalesced(async () => {
  try {
    chat.statuses = await api.chatStatus()
  } catch {
    // As above.
  }
})

// How often the reply being written is redrawn. Its pieces arrive far more often, and
// each redraw renders the whole draft.
const DRAFT_MS = 100
let pendingDraft = ''
let draftTimer: ReturnType<typeof setTimeout> | undefined

export function appendDraft(taskId: number | null, text: string) {
  if (taskId !== chat.task) return
  pendingDraft += text
  draftTimer ??= setTimeout(() => {
    draftTimer = undefined
    chat.draft += pendingDraft
    pendingDraft = ''
  }, DRAFT_MS)
}

export function statusOf(taskId: number | null): ManagerStatus | undefined {
  return chat.statuses.find((status) => status.task_id === taskId)
}

// Whether a running subagent of some manager works on the item.
export function workedOn(itemId: number): boolean {
  return chat.statuses.some((status) => status.items.includes(itemId))
}

// Shows a manager's conversation. Moving around the board never does this by itself.
export function selectChat(taskId: number | null) {
  chat.open = true
  chat.selections++
  if (taskId === chat.task) return
  chat.task = taskId
  pendingDraft = ''
  Object.assign(chat, blank())
  refreshStatuses()
  reloadShown()
}

async function send(request: Promise<unknown>) {
  // What the user just did is shown as soon as spoold announces it, without the wait.
  lastReload = -Infinity
  try {
    await request
  } catch (error) {
    chat.error = error instanceof Error ? error.message : String(error)
  }
}

// `images` are the files attached to the message, each in base64. Answers whether spoold
// took the message.
export async function say(body: string, images: string[] = []): Promise<boolean> {
  const task = chat.task
  // Shown as working at once; spoold confirms through the event stream.
  chat.busy = true
  chat.error = null
  lastReload = -Infinity
  try {
    await api.say(body, images, task)
    return true
  } catch (error) {
    // A message spoold refused, such as one with an image it cannot take, starts nothing.
    // The user may have switched to another chat meanwhile, which this does not concern.
    if (task === chat.task) {
      chat.busy = false
      chat.error = error instanceof Error ? error.message : String(error)
    }
    return false
  }
}

export function answer(allow: boolean) {
  chat.approval = null
  send(api.answerApproval(allow, chat.task))
}

export function setChatWidth(width: number) {
  chat.width = Math.round(width)
  localStorage.setItem(WIDTH_KEY, String(chat.width))
}

// Interrupts the reply the manager is working on.
export function stop() {
  send(api.stop(chat.task))
}

// The header shows the new model once spoold announces it through the event stream.
export function setModel(model: string) {
  chat.error = null
  send(api.setModel(model, chat.task))
}

// As for the model. Without a level, Claude Code picks the one it has for the model.
export function setEffort(effort: string | null) {
  chat.error = null
  send(api.setEffort(effort, chat.task))
}

export function newConversation() {
  send(api.newConversation(chat.task))
}
