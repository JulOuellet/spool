// Keeps a scrolling log at its end for as long as the user is there, and leaves it where
// they put it once they have scrolled up.

// How near the end, in pixels, scrolling down takes up following again.
const NEAR = 40

export class Follow {
  following = $state(true)
  // Whether something arrived since the user left the end.
  missed = $state(false)
  #log?: HTMLElement
  #top = 0

  // A Svelte action, for the element that scrolls.
  watch = (log: HTMLElement) => {
    this.#log = log
    this.toEnd()
    const off = new AbortController()
    const options = { passive: true, signal: off.signal }

    // Only a move up is the user leaving the end: what arrives lengthens the log without
    // moving it, and the scrolling done here is no move, since it records where it went.
    // Content that got shorter moves the log up as well, but leaves it at its very end.
    const onscroll = () => {
      const moved = log.scrollTop - this.#top
      this.#top = log.scrollTop
      const gap = log.scrollHeight - log.scrollTop - log.clientHeight
      if (moved < 0 && gap > 1) this.following = false
      else if (moved !== 0 && gap <= NEAR) this.toEnd()
    }
    log.addEventListener('scroll', onscroll, options)

    // The wheel's own scroll event comes a moment later, and scrolling to the end in
    // between would cancel the move the wheel has started.
    const onwheel = (event: WheelEvent) => {
      if (event.deltaY < 0 && log.scrollTop > 0) this.following = false
    }
    log.addEventListener('wheel', onwheel, options)

    // The log gets shorter when something appears under it, which would hide its end.
    const resized = new ResizeObserver(this.keep)
    resized.observe(log)

    return {
      destroy: () => {
        off.abort()
        resized.disconnect()
      },
    }
  }

  toEnd = () => {
    this.following = true
    this.missed = false
    this.keep()
  }

  // For a change of the log's height that brings nothing new, such as a loaded image.
  keep = () => {
    const log = this.#log
    if (!log || !this.following) return
    log.scrollTo({ top: log.scrollHeight })
    this.#top = log.scrollTop
  }

  // For new content.
  arrived = () => {
    if (!this.following) this.missed = true
    this.keep()
  }
}
