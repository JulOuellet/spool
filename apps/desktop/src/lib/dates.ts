// Dates are ISO day strings ("2026-12-08"), compared and shifted in whole days.

const DAY_MS = 24 * 60 * 60 * 1000

function toUtc(day: string): number {
  return Date.parse(`${day}T00:00:00Z`)
}

export function today(): string {
  const now = new Date()
  const local = new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()))
  return local.toISOString().slice(0, 10)
}

export function addDays(day: string, count: number): string {
  return new Date(toUtc(day) + count * DAY_MS).toISOString().slice(0, 10)
}

export function daysBetween(from: string, to: string): number {
  return Math.round((toUtc(to) - toUtc(from)) / DAY_MS)
}

export function formatDay(day: string): string {
  return new Date(toUtc(day)).toLocaleDateString(undefined, {
    day: 'numeric',
    month: 'short',
    timeZone: 'UTC',
  })
}

export function describeDue(due: string): string {
  const days = daysBetween(today(), due)
  if (days < 0) return `${-days} day${days === -1 ? '' : 's'} overdue`
  if (days === 0) return 'due today'
  return `due in ${days} day${days === 1 ? '' : 's'}`
}

export function startOfWeek(day: string): string {
  const weekday = new Date(toUtc(day)).getUTCDay()
  return addDays(day, -((weekday + 6) % 7))
}

// A moment (ISO text with a time) as the time of day, with the day when it is not today.
export function formatTime(moment: string): string {
  const date = new Date(moment)
  const time = date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  if (date.toDateString() === new Date().toDateString()) return time
  return `${date.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })}, ${time}`
}
