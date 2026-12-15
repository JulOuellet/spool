// What is typed in each chat's input and not sent yet. The text is remembered between
// visits; the attached images are not, being too large for local storage.

import type { Scope } from './api'
import { chat } from './chat.svelte'

const KEY = 'spool.chat.drafts'
const ROOT = 'root'
// How long a change may wait before it is stored, so that typing does not store each key.
const SAVE_MS = 300

// A task's id, or `chat:<id>` for a standalone chat.
const key = (scope: Scope) => String(scope ?? ROOT)

const texts = $state<Record<string, string>>(stored())
// As data URLs.
const images = $state<Record<string, string[]>>({})

function stored(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '') ?? {}
  } catch {
    return {}
  }
}

let saveTimer: ReturnType<typeof setTimeout> | undefined

function save() {
  clearTimeout(saveTimer)
  saveTimer = undefined
  localStorage.setItem(KEY, JSON.stringify(texts))
}

addEventListener('pagehide', save)

export function textOf(scope: Scope): string {
  return texts[key(scope)] ?? ''
}

export function setText(scope: Scope, text: string) {
  if (text) texts[key(scope)] = text
  else delete texts[key(scope)]
  saveTimer ??= setTimeout(save, SAVE_MS)
}

export function imagesOf(scope: Scope): string[] {
  return images[key(scope)] ?? []
}

export function setImages(scope: Scope, urls: string[]) {
  if (urls.length > 0) images[key(scope)] = urls
  else delete images[key(scope)]
}

// The draft of the shown chat.
export const draft = {
  get text() {
    return textOf(chat.scope)
  },
  set text(text: string) {
    setText(chat.scope, text)
  },
  get images() {
    return imagesOf(chat.scope)
  },
  set images(urls: string[]) {
    setImages(chat.scope, urls)
  },
}

// Drops the drafts of the chats that are gone: `scopes` are those that remain, besides
// the main manager's.
export function keepDrafts(scopes: Scope[]) {
  const kept = new Set([ROOT, ...scopes.map(key)])
  const gone = (drafts: Record<string, unknown>) =>
    Object.keys(drafts).filter((key) => !kept.has(key))
  for (const key of gone(texts)) {
    delete texts[key]
    saveTimer ??= setTimeout(save, SAVE_MS)
  }
  for (const key of gone(images)) delete images[key]
}
