// The conversation with the root manager, kept current through spoold's event stream.
// Task managers' conversations are not shown yet, so their events are ignored.

import { api, type Approval, type ChatMessage } from './api'

export const chat = $state({
  messages: [] as ChatMessage[],
  // Whether the manager is working on a reply.
  busy: false,
  // The part of the reply written so far.
  draft: '',
  approval: null as Approval | null,
  error: null as string | null,
  // Whether the panel is shown.
  open: true,
})

export async function refreshChat(taskId: number | null) {
  if (taskId !== null) return
  try {
    Object.assign(chat, await api.chat())
  } catch {
    // The board already reports that spoold cannot be reached.
  }
}

export function appendDraft(taskId: number | null, text: string) {
  if (taskId === null) chat.draft += text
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
  send(api.say(body))
}

export function answer(allow: boolean) {
  chat.approval = null
  send(api.answerApproval(allow))
}

export function newConversation() {
  send(api.newConversation())
}
