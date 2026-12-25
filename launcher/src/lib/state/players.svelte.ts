import type { Commands } from '../backend/commands'

/** How often the number is asked for while it is on screen. The backend holds to it too, whatever asks. */
export const PLAYERS_EVERY_MS = 5 * 60 * 1000

export interface PlayersDeps {
  commands: Pick<Commands, 'playersNow'>
  /** This launcher counts its games and the player left that on: who does not count is not told the count. */
  wanted: () => boolean
}

/** How many people are in game now, for the PLAY page: the team's own count (live_count.rs). */
export class PlayersStore {
  #playing = $state<number | null>(null)
  #askedAt = -Infinity
  readonly #deps: PlayersDeps

  constructor(deps: PlayersDeps) {
    this.#deps = deps
  }

  /** Null for nothing to show: not known, not wanted, or nobody. */
  get playing(): number | null {
    return this.#deps.wanted() && this.#playing ? this.#playing : null
  }

  /** The number is on screen until the function returned is called: asked for now when it is old, then from time to time. */
  watch(): () => void {
    if (!this.#deps.wanted()) return () => {}
    let timer: ReturnType<typeof setTimeout> | undefined
    const next = (): void => {
      const wait = this.#askedAt + PLAYERS_EVERY_MS - Date.now()
      if (wait <= 0) void this.#ask()
      timer = setTimeout(next, wait <= 0 ? PLAYERS_EVERY_MS : wait)
    }
    next()
    return () => clearTimeout(timer)
  }

  async #ask(): Promise<void> {
    this.#askedAt = Date.now()
    try {
      this.#playing = await this.#deps.commands.playersNow()
    } catch {
      // A number that nothing confirms is not shown.
      this.#playing = null
    }
  }
}
