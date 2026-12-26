/**
 * The first steps: the game's folder, Mandy's files, the player's saves. Shown on PLAY at the very first opening, even
 * when everything was found by itself (`firstSteps` in config.json, which no older config has), and whenever PLAY misses
 * a folder. Once on screen they stay until their Continue: the player sees the steps done.
 */
export class FirstSteps {
  #held = $state(false)
  readonly #deps: { due: () => boolean; needsSetup: () => boolean; markDone: () => void }

  constructor(deps: { due: () => boolean; needsSetup: () => boolean; markDone: () => void }) {
    this.#deps = deps
  }

  get open(): boolean {
    return this.#held || this.#deps.due() || this.#deps.needsSetup()
  }

  /** They are on screen: a folder found meanwhile does not take them away. */
  hold(): void {
    this.#held = true
  }

  /** Continue. */
  close(): void {
    this.#held = false
    this.#deps.markDone()
  }
}
