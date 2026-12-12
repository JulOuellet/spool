// How much of the user's Claude plan is used. It belongs to the account, so there is one
// figure for the whole board, whichever chat is shown.

import { api, type LimitView } from './api'
import { coalesced } from './coalesce'

// spoold asks Claude Code again when it is read and its figures are over a minute old, so
// reading now and then keeps them current while no manager works.
const RELOAD_MS = 5 * 60_000
const CLOCK_MS = 30_000

export const usage = $state({
  limits: [] as LimitView[],
  // The time, moved along so that what is said relative to it is redrawn.
  now: Date.now(),
})

export const refreshUsage = coalesced(async () => {
  try {
    usage.limits = (await api.usage()).limits
    usage.now = Date.now()
  } catch {
    // The board already says so when spoold cannot be reached.
  }
})

// Keeps the usage current. Returns a function that stops.
export function followUsage(): () => void {
  const reload = setInterval(refreshUsage, RELOAD_MS)
  const clock = setInterval(() => (usage.now = Date.now()), CLOCK_MS)
  return () => {
    clearInterval(reload)
    clearInterval(clock)
  }
}

// A length of time in its two largest units: "12 min", "3 h 5 min", "6 d 3 h".
export function span(ms: number): string {
  const minutes = Math.floor(ms / 60_000)
  const [days, hours] = [Math.floor(minutes / 1440), Math.floor(minutes / 60) % 24]
  if (days > 0) return `${days} d ${hours} h`
  if (hours > 0) return `${hours} h ${minutes % 60} min`
  return minutes > 0 ? `${minutes} min` : 'less than a minute'
}

// A time of today as "21:30", of another day as "Thu 12:00".
export function clockTime(iso: string, now: number): string {
  const time = new Date(iso)
  const sameDay = time.toDateString() === new Date(now).toDateString()
  return time.toLocaleString(undefined, {
    weekday: sameDay ? undefined : 'short',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  })
}
