// The conversations with the managers and the standalone chats, kept current through
// spoold's event stream. One is shown at a time: the root manager's, one task's manager's,
// or a standalone chat's.

import {
  api,
  type Approval,
  type ChatMessage,
  type ContextUsage,
  type ManagerStatus,
  type Scope,
  scopeOf,
  standaloneScope,
  type StandaloneView,
  type Subagent,
} from './api'
import { coalesced } from './coalesce'

// Docked: a panel beside the board, as wide as the user made it. Focus: the whole window.
export type ChatSize = 'docked' | 'focus'

const SHARE_KEY = 'spool.chat.share'
// The board and the docked chat split the window in two halves.
const DEFAULT_SHARE = 0.5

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
  // Whose conversation is shown.
  scope: null as Scope,
  // True from the moment a chat is chosen until its conversation has been read.
  loading: true,
  ...blank(),
  // The standalone chats, closed ones included.
  chats: [] as StandaloneView[],
  // What every manager is doing and which chats are unread, for the markers on chats and
  // tasks.
  statuses: [] as ManagerStatus[],
  open: true,
  // What the panel shows: the conversation with the manager, or a shell in its folder.
  mode: 'chat' as 'chat' | 'terminal',
  size: 'docked' as ChatSize,
  // How much of the window's width the docked panel takes, from 0 to 1; remembered
  // between visits. A share, so that it holds when the window changes size.
  share: Number(localStorage.getItem(SHARE_KEY)) || DEFAULT_SHARE,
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
    const status = reading ? statusOf(chat.scope) : undefined
    if (!status?.unread) return
    // Gone at once here; spoold's answer would only come with the next reload.
    status.unread = null
    api.seen(chat.scope).catch(() => {})
  })
})

// How often the shown conversation is reloaded while its manager keeps announcing changes.
// Each reload reads the whole conversation, and several a second hold up typing.
const RELOAD_MS = 1000
let lastReload = -Infinity
let reloadTimer: ReturnType<typeof setTimeout> | undefined
// The chat whose manager was last asked for its model, which a manager that never ran
// does not know: undefined for none yet.
let askedModelOf: Scope | undefined

// Called when the conversation of `scope` changed. The shown one is reloaded at once after
// a quiet moment; changes that follow closely share a reload.
export function refreshChat(scope: Scope) {
  refreshStatuses()
  if (scope !== chat.scope) return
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
  const scope = chat.scope
  try {
    const view = await api.chat(scope)
    // The user may have switched to another chat while this was loading.
    if (scope !== chat.scope) return
    pendingDraft = ''
    Object.assign(chat, { ...view, messages: merged(chat.messages, view.messages) })
    chat.loading = false
    if (view.model === null && askedModelOf !== scope) {
      askedModelOf = scope
      // Listing the commands starts the chat's Claude Code, which tells spoold its
      // model. No model is reached, and spoold announces the answer.
      api.commands(scope).catch(() => {})
    }
  } catch {
    // The board already reports that spoold cannot be reached.
    if (scope === chat.scope) chat.loading = false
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

export function appendDraft(scope: Scope, text: string) {
  if (scope !== chat.scope) return
  pendingDraft += text
  draftTimer ??= setTimeout(() => {
    draftTimer = undefined
    chat.draft += pendingDraft
    pendingDraft = ''
  }, DRAFT_MS)
}

export function statusOf(scope: Scope): ManagerStatus | undefined {
  return chat.statuses.find((status) => scopeOf(status.task_id, status.chat_id) === scope)
}

// Whether a running subagent of some manager works on the item.
export function workedOn(itemId: number): boolean {
  return chat.statuses.some((status) => status.items.includes(itemId))
}

// Shows a conversation. Moving around the board never does this by itself.
export function selectChat(scope: Scope) {
  chat.open = true
  chat.selections++
  if (scope === chat.scope) return
  chat.scope = scope
  chat.loading = true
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
  const scope = chat.scope
  // Shown as working at once; spoold confirms through the event stream.
  chat.busy = true
  chat.error = null
  lastReload = -Infinity
  try {
    await api.say(body, images, scope)
    return true
  } catch (error) {
    // A message spoold refused, such as one with an image it cannot take, starts nothing.
    // The user may have switched to another chat meanwhile, which this does not concern.
    if (scope === chat.scope) {
      chat.busy = false
      chat.error = error instanceof Error ? error.message : String(error)
    }
    return false
  }
}

export function answer(allow: boolean) {
  chat.approval = null
  send(api.answerApproval(allow, chat.scope))
}

export function setChatShare(share: number) {
  chat.share = Math.round(share * 1000) / 1000
  localStorage.setItem(SHARE_KEY, String(chat.share))
}

// Interrupts the reply the manager is working on.
export function stop() {
  send(api.stop(chat.scope))
}

// The header shows the new model once spoold announces it through the event stream.
export function setModel(model: string) {
  chat.error = null
  send(api.setModel(model, chat.scope))
}

// As for the model. Without a level, Claude Code picks the one it has for the model.
export function setEffort(effort: string | null) {
  chat.error = null
  send(api.setEffort(effort, chat.scope))
}

export function newConversation() {
  send(api.newConversation(chat.scope))
}

// The standalone chat that is shown, if one is.
export function shownStandalone(): StandaloneView | undefined {
  return chat.chats.find((standalone) => standaloneScope(standalone.id) === chat.scope)
}

// Takes in the standalone chats as spoold has them. One that was closed or deleted while
// it was shown, here or by another window, gives way to the main manager.
export function setChats(chats: StandaloneView[]) {
  chat.chats = chats
  const shown = typeof chat.scope === 'string'
  if (shown && shownStandalone()?.closed_at !== null) selectChat(null)
}

// Takes in the ids of the tasks on the board. The chat of one that was archived or deleted
// while it was shown gives way to the main manager, without opening the panel.
export function setTaskChats(tasks: number[]) {
  if (typeof chat.scope !== 'number' || tasks.includes(chat.scope)) return
  const open = chat.open
  selectChat(null)
  chat.open = open
}

function keepChat(standalone: StandaloneView) {
  const others = chat.chats.filter((other) => other.id !== standalone.id)
  chat.chats = [...others, standalone].sort((a, b) => a.id - b.id)
}

// Creates a standalone chat in `dir` and shows it. `model` is one of Claude Code's, or
// null to let it decide. Fails with spoold's reason, such as a folder that does not exist.
export async function createChat(dir: string, model: string | null) {
  const created = await api.createChat(dir, model)
  keepChat(created)
  selectChat(standaloneScope(created.id))
}

export function renameChat(id: number, name: string) {
  send(api.renameChat(id, name).then(keepChat))
}

// Closing hides a chat and stops what it runs; its conversation is kept for a reopening.
export function closeChat(id: number) {
  send(api.setChatClosed(id, true).then(setShown))
}

export async function reopenChat(id: number) {
  await send(api.setChatClosed(id, false).then(keepChat))
  selectChat(standaloneScope(id))
}

// For good: its conversations go with it.
export function deleteChat(id: number) {
  send(api.deleteChat(id).then(() => setChats(chat.chats.filter((other) => other.id !== id))))
}

function setShown(standalone: StandaloneView) {
  keepChat(standalone)
  setChats(chat.chats)
}

// Shows a standalone chat, unless it is closed.
export function showStandalone(id: number) {
  const open = chat.chats.some((standalone) => standalone.id === id && !standalone.closed_at)
  if (open) selectChat(standaloneScope(id))
}
