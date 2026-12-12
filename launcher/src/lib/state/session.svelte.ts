import { createSubscriber } from 'svelte/reactivity'

/**
 * The time since the game started playing, in whole seconds, to show; null when it is not playing or nobody can see the
 * window (`seen` false: hidden, minimised or another app in front). Kept as a start time: the readers mounted in the
 * page get a new value once a second only while the window is seen; not seen, no timer and no time (no stale number);
 * seen again, the readers are right at once.
 */
export class SessionClock {
  /** When the game started playing (ms since the epoch); null when it is not playing. */
  #startedAt = $state<number | null>(null)
  readonly #seen: () => boolean
  readonly #subscribe: () => void
  readonly #stop: () => void
  /** Ends the tick of the readers mounted now (destroy). */
  #stopTicking: (() => void) | null = null

  /**
   * @param playing whether the game plays now (reactive).
   * @param seen whether someone can see the window change (reactive; the motion budget's `seen`): the clock has no
   *   listener of its own and never polls.
   */
  constructor(playing: () => boolean, seen: () => boolean) {
    this.#seen = seen
    this.#stop = $effect.root(() => {
      $effect(() => {
        this.#startedAt = playing() ? Date.now() : null
      })
    })
    // A reader subscribes only while the window is seen: once it is not, the reader reads null, drops its subscription
    // and the last one gone clears the timer.
    this.#subscribe = createSubscriber((update) => {
      const timer = setInterval(update, 1000)
      const stop = (): void => clearInterval(timer)
      this.#stopTicking = stop
      return stop
    })
  }

  get secs(): number | null {
    const startedAt = this.#startedAt
    if (startedAt === null || !this.#seen()) return null
    this.#subscribe()
    return Math.floor((Date.now() - startedAt) / 1000)
  }

  /**
   * The time since the game started playing, seen or not, read once: no reader subscribes, nothing ticks. For what holds
   * a place while the time is not shown (the chip's width). Null when it is not playing.
   */
  peek(): number | null {
    const startedAt = this.#startedAt
    return startedAt === null ? null : Math.floor((Date.now() - startedAt) / 1000)
  }

  destroy(): void {
    this.#stop()
    this.#stopTicking?.()
    this.#stopTicking = null
  }
}
