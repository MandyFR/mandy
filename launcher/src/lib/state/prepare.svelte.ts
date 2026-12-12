import type { Commands } from '../backend/commands'
import type { Config, PrepareState } from '../backend/types'

export interface PrepareDeps {
  commands: Pick<Commands, 'prepareStatus'>
  config: () => Config
}

/** Whether the pipelines on record fit this leonida.exe, card and driver. Any failure is `unknown`. */
export class PrepareStore {
  #state = $state<PrepareState>('unknown')
  #request = 0
  readonly #deps: PrepareDeps

  constructor(deps: PrepareDeps) {
    this.#deps = deps
  }

  get state(): PrepareState {
    return this.#state
  }

  /** Asks again; an answer that arrives after a newer request was made is dropped. */
  async refresh(): Promise<void> {
    const request = ++this.#request
    let next: PrepareState
    try {
      next = (await this.#deps.commands.prepareStatus(this.#deps.config())).state
    } catch {
      next = 'unknown'
    }
    if (request === this.#request) this.#state = next
  }
}
