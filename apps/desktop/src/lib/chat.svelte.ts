// The conversations with the managers, kept current through spoold's event stream. One
// is shown at a time: the root manager's, or one task's manager's.

import { api, type Approval, type ChatMessage, type ManagerStatus } from './api'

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
})

export const chat = $state({
  // Whose conversation is shown: a task's id, or null for the root manager.
  task: null as number | null,
  ...blank(),
  // What every running manager is doing, for the markers on chats and tasks.
  statuses: [] as ManagerStatus[],
  open: true,
  // What the panel shows: the conversation with the manager, or a shell in its folder.
  mode: 'chat' as 'chat' | 'terminal',
  size: 'docked' as ChatSize,
  // Of the docked panel, in pixels; remembered between visits.
  width: Number(localStorage.getItem(WIDTH_KEY)) || DEFAULT_WIDTH,
  // Counts the times a chat was chosen; the board moves to its task each time.
  selections: 0,
})

// Called when the conversation of `taskId` changed (null for the root manager).
export async function refreshChat(taskId: number | null) {
  refreshStatuses()
  if (taskId !== chat.task) return
  try {
    const view = await api.chat(taskId)
    // The user may have switched to another chat while this was loading.
    if (taskId === chat.task) Object.assign(chat, view)
  } catch {
    // The board already reports that spoold cannot be reached.
  }
}

async function refreshStatuses() {
  try {
    chat.statuses = await api.chatStatus()
  } catch {
    // As above.
  }
}

export function appendDraft(taskId: number | null, text: string) {
  if (taskId === chat.task) chat.draft += text
}

export function statusOf(taskId: number | null): ManagerStatus | undefined {
  return chat.statuses.find((status) => status.task_id === taskId)
}

// Shows a manager's conversation. Moving around the board never does this by itself.
export function selectChat(taskId: number | null) {
  chat.open = true
  chat.selections++
  if (taskId === chat.task) return
  chat.task = taskId
  Object.assign(chat, blank())
  refreshChat(taskId)
}

async function send(request: Promise<unknown>) {
  try {
    await request
  } catch (error) {
    chat.error = error instanceof Error ? error.message : String(error)
  }
}

export function say(body: string) {
  // Shown as working at once; spoold confirms through the event stream.
  chat.busy = true
  chat.error = null
  send(api.say(body, chat.task))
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

export function newConversation() {
  send(api.newConversation(chat.task))
}
