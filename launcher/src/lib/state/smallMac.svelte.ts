import type { Hardware } from '../backend/types'
import { smallMacMisses, type Advised } from './recommended'
import type { SettingsStore } from './settings.svelte'

export type SmallMacState = { kind: 'idle' } | { kind: 'asked'; items: readonly Advised[] }

/** What the player wants to keep as it is, for good: this Mac's own, like the window's other marks. */
const KEPT_KEY = 'mandy.smallMacKept'

function kept(): string[] {
  try {
    return (window.localStorage.getItem(KEPT_KEY) ?? '').split(' ')
  } catch {
    return []
  }
}

/** A Mac with 16 or 18 GB before a start: the settings that keep the game from running out of memory, one click away. */
export class SmallMacStore {
  #state = $state.raw<SmallMacState>({ kind: 'idle' })
  #play: () => void = () => {}
  readonly #hardware: () => Hardware | null
  readonly #settings: Pick<SettingsStore, 'config' | 'values' | 'setLaunch' | 'setValue'>

  constructor(
    hardware: () => Hardware | null,
    settings: Pick<SettingsStore, 'config' | 'values' | 'setLaunch' | 'setValue'>,
  ) {
    this.#hardware = hardware
    this.#settings = settings
  }

  get state(): SmallMacState {
    return this.#state
  }

  /** Asks, where there is something to change that the player did not keep; `play` goes on with the start then. */
  ask(play: () => void): boolean {
    const items = smallMacMisses(this.#hardware(), this.#settings.config, this.#settings.values)
    const known = kept()
    if (items.every(({ key }) => known.includes(key))) return false
    this.#play = play
    this.#state = { kind: 'asked', items }
    return true
  }

  change(): void {
    if (this.#state.kind !== 'asked') return
    for (const { key, kind, value } of this.#state.items) {
      if (kind === 'launch') this.#settings.setLaunch(key as 'resolution', value)
      else this.#settings.setValue(key, value)
    }
    this.#goOn()
  }

  keep(): void {
    if (this.#state.kind !== 'asked') return
    const keys = this.#state.items.map(({ key }) => key)
    try {
      window.localStorage.setItem(KEPT_KEY, keys.join(' '))
    } catch {
      // Not kept: it is asked again at the next start.
    }
    this.#goOn()
  }

  close(): void {
    this.#state = { kind: 'idle' }
  }

  #goOn(): void {
    this.close()
    this.#play()
  }
}
