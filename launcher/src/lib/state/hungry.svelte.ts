import type { Commands } from '../backend'
import type { Hungry } from '../backend/types'

export type HungryState =
  | { kind: 'idle' }
  | { kind: 'asked'; hungry: Hungry }
  /** Those picked were asked to quit, and have some seconds for it. */
  | { kind: 'closing' }
  /** These did not: they may want to know what becomes of unsaved work. */
  | { kind: 'left'; names: string[] }

/** A Mac short of memory before PLAY: the player picks which programs quit for the game, or none. */
export class HungryStore {
  #state = $state.raw<HungryState>({ kind: 'idle' })
  #picked = $state.raw<readonly number[]>([])
  #play: () => void = () => {}
  readonly #commands: Pick<Commands, 'quitApps'>

  constructor(commands: Pick<Commands, 'quitApps'>) {
    this.#commands = commands
  }

  get state(): HungryState {
    return this.#state
  }

  /** How many are picked, and what they hold. */
  get picked(): { count: number; bytes: number } {
    const apps = this.#state.kind === 'asked' ? this.#state.hungry.apps.filter(({ pid }) => this.isPicked(pid)) : []
    return { count: apps.length, bytes: apps.reduce((sum, app) => sum + app.bytes, 0) }
  }

  isPicked(pid: number): boolean {
    return this.#picked.includes(pid)
  }

  /** Nothing is picked by itself. `play` goes on with the start once the player says so. */
  ask(hungry: Hungry, play: () => void): void {
    this.#play = play
    this.#picked = []
    this.#state = { kind: 'asked', hungry }
  }

  toggle(pid: number): void {
    this.#picked = this.isPicked(pid) ? this.#picked.filter((other) => other !== pid) : [...this.#picked, pid]
  }

  /** Asks those picked to quit, then plays; one that stays is named first. */
  async quit(): Promise<void> {
    if (this.#state.kind !== 'asked' || this.#picked.length === 0) return
    this.#state = { kind: 'closing' }
    let names: string[] = []
    try {
      names = await this.#commands.quitApps([...this.#picked])
    } catch {
      // Nobody could be asked: the game starts with the memory there is.
    }
    if (names.length > 0) this.#state = { kind: 'left', names }
    else this.play()
  }

  play(): void {
    this.#state = { kind: 'idle' }
    this.#play()
  }

  close(): void {
    if (this.#state.kind !== 'closing') this.#state = { kind: 'idle' }
  }
}
