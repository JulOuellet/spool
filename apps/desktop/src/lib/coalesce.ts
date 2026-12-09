// Wraps a reload so that it never runs twice at once: calls made while it runs share a
// single further run when it ends. A burst of events costs two loads, not one each.
// The promise settles once a load that started after the call has finished.
export function coalesced(load: () => Promise<void>): () => Promise<void> {
  let current: Promise<void> | null = null
  let next: Promise<void> | null = null

  function run(): Promise<void> {
    if (!current) {
      current = load().finally(() => (current = null))
      return current
    }
    next ??= current
      .catch(() => {})
      .then(() => {
        next = null
        return run()
      })
    return next
  }
  return run
}
