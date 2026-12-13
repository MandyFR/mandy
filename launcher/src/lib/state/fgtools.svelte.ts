import type { Commands } from '../backend/commands'
import type { Config, FgTools } from '../backend/types'

export interface FgToolsDeps {
  commands: Pick<Commands, 'fgTools'>
  config: () => Config
}

/** What the game would find beside it for frame generation. Null when this leonida.exe cannot say. */
export class FgToolsStore {
  #tools = $state<FgTools | null>(null)
  #request = 0
  readonly #deps: FgToolsDeps

  constructor(deps: FgToolsDeps) {
    this.#deps = deps
  }

  get tools(): FgTools | null {
    return this.#tools
  }

  async refresh(): Promise<void> {
    const request = ++this.#request
    const config = this.#deps.config()
    let next: FgTools | null = null
    if (config.paths.leonidaExe) {
      try {
        next = await this.#deps.commands.fgTools(config)
      } catch {
        next = null
      }
    }
    if (request === this.#request) this.#tools = next
  }
}
