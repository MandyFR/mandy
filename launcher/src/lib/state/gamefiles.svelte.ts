import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { Config, GameFilesCheck, GameFilesProgress } from '../backend/types'
import { messageOf } from '../util'

export type GameFilesState =
  | { kind: 'idle' }
  | { kind: 'checking'; progress: GameFilesProgress | null }
  | { kind: 'done'; result: GameFilesCheck }
  | { kind: 'failed'; message: string }

export interface GameFilesDeps {
  commands: Pick<Commands, 'checkGameFiles' | 'cancelGameFilesCheck'>
  events: Pick<Events, 'onGameFilesProgress'>
  config: () => Config
}

/** The full check of the game's files (every SHA-256 against the manifest). */
export class GameFilesStore {
  #state = $state<GameFilesState>({ kind: 'idle' })
  readonly #deps: GameFilesDeps

  constructor(deps: GameFilesDeps) {
    this.#deps = deps
  }

  get state(): GameFilesState {
    return this.#state
  }

  /** Runs the check with its progress shown; ignored while one runs. */
  async start(): Promise<void> {
    if (this.#state.kind === 'checking') return
    this.#state = { kind: 'checking', progress: null }
    let unlisten: (() => void) | undefined
    try {
      unlisten = await this.#deps.events.onGameFilesProgress((progress) => {
        if (this.#state.kind === 'checking') this.#state = { kind: 'checking', progress }
      })
      const result = await this.#deps.commands.checkGameFiles(this.#deps.config())
      this.#state = { kind: 'done', result }
    } catch (error) {
      this.#state = { kind: 'failed', message: messageOf(error) }
    } finally {
      unlisten?.()
    }
  }

  /**
   * Asks the backend to stop; the running check then ends with a `cancelled` result. A refusal rejects. Nothing is asked
   * when no check runs.
   */
  async cancel(): Promise<void> {
    if (this.#state.kind !== 'checking') return
    await this.#deps.commands.cancelGameFilesCheck()
  }
}
