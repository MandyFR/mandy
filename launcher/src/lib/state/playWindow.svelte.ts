/** Where the window keeps the "minimise while playing" choice between starts. */
export const MINIMIZE_WHILE_PLAYING_KEY = 'mandy.minimizeWhilePlaying'

function read(): boolean {
  try {
    return localStorage.getItem(MINIMIZE_WHILE_PLAYING_KEY) === '1'
  } catch {
    return false
  }
}

/** The window moves its own state through these: tests give their own. */
export interface PlayWindowControls {
  minimize(): Promise<void>
  restore(): Promise<void>
}

/**
 * The launcher out of the way while the game runs: minimised once the game is up (off by default), brought back and
 * focused when the run ends. Only a window this store minimised is brought back: one the player minimised or
 * restored by hand while playing is left as it is.
 */
export class PlayWindow {
  #on = $state(read())
  #minimizedByUs = false
  #window: PlayWindowControls

  constructor(window: PlayWindowControls) {
    this.#window = window
  }

  get on(): boolean {
    return this.#on
  }

  set(on: boolean): void {
    this.#on = on
    try {
      localStorage.setItem(MINIMIZE_WHILE_PLAYING_KEY, on ? '1' : '0')
    } catch {
      // The storage can be unavailable: the choice still applies for this page load.
    }
  }

  /** The game reached playing. */
  playing(): void {
    if (!this.#on || this.#minimizedByUs) return
    this.#minimizedByUs = true
    this.#window.minimize().catch(() => {
      this.#minimizedByUs = false
    })
  }

  /** The run ended (ready or failed): a crash notice or the end of a session is seen at once. */
  ended(): void {
    if (!this.#minimizedByUs) return
    this.#minimizedByUs = false
    this.#window.restore().catch(() => {})
  }
}
