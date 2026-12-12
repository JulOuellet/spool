// What is typed in each chat's input and not sent yet. The text is remembered between
// visits; the attached images are not, being too large for local storage.

import { chat } from './chat.svelte'

const KEY = 'spool.chat.drafts'
const ROOT = 'root'
// How long a change may wait before it is stored, so that typing does not store each key.
const SAVE_MS = 300

const key = (task: number | null) => String(task ?? ROOT)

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

export function textOf(task: number | null): string {
  return texts[key(task)] ?? ''
}

export function setText(task: number | null, text: string) {
  if (text) texts[key(task)] = text
  else delete texts[key(task)]
  saveTimer ??= setTimeout(save, SAVE_MS)
}

export function imagesOf(task: number | null): string[] {
  return images[key(task)] ?? []
}

export function setImages(task: number | null, urls: string[]) {
  if (urls.length > 0) images[key(task)] = urls
  else delete images[key(task)]
}

// The draft of the shown chat.
export const draft = {
  get text() {
    return textOf(chat.task)
  },
  set text(text: string) {
    setText(chat.task, text)
  },
  get images() {
    return imagesOf(chat.task)
  },
  set images(urls: string[]) {
    setImages(chat.task, urls)
  },
}

// Drops the drafts of the chats that are gone: `tasks` are the ids of those that remain.
export function keepDrafts(tasks: number[]) {
  const kept = new Set([ROOT, ...tasks.map(String)])
  for (const gone of Object.keys(texts).filter((key) => !kept.has(key))) setText(Number(gone), '')
  for (const gone of Object.keys(images).filter((key) => !kept.has(key))) delete images[gone]
}
