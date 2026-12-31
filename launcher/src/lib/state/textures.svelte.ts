import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { Config, TexturesAhead } from '../backend/types'
import type { SettingsStore } from './settings.svelte'

/** `LaunchOptions.texturesAhead`: none, the large ones, or all. */
export type TexturesChoice = 'no' | 'large' | 'all'

/** What each choice takes on the disk, in bytes, as the engine counts it (`textures.rs`). */
export const TEXTURES_ROOM = { large: 17 * 1024 ** 3, all: 152 * 1024 ** 3 } as const

/** So much stays free on the drive. */
export const TEXTURES_SPARE = 20 * 1024 ** 3

export interface TexturesDeps {
  commands: Pick<Commands, 'texturesAhead' | 'startTextures' | 'pauseTextures' | 'deleteTextures'>
  events: Pick<Events, 'onTexturesAhead'>
  settings: Pick<SettingsStore, 'config' | 'flush'>
}

/**
 * The game's textures made ready ahead, for the native engine. Nothing begins by itself: `start` is a button's, and after a
 * pause, by the player or by a game, so is going on.
 */
export class TexturesStore {
  #now = $state.raw<TexturesAhead | null>(null)
  /** An answer is waited for: a second click does nothing. */
  #asked = $state(false)
  readonly #deps: TexturesDeps

  constructor(deps: TexturesDeps) {
    this.#deps = deps
  }

  /** What there is on this PC; null until it was looked for. */
  get now(): TexturesAhead | null {
    return this.#now
  }

  /** This PC's engine can make them. */
  get offered(): boolean {
    return this.#now?.there === true
  }

  get asked(): boolean {
    return this.#asked
  }

  /** The bytes a choice still lacks on the drive, with what stays free; 0: there is room, or the drive does not say. */
  lacking(choice: 'large' | 'all'): number {
    if (!this.#now || this.#now.free === null) return 0
    const left = Math.max(0, TEXTURES_ROOM[choice] - this.#now.made)
    return Math.max(0, left + TEXTURES_SPARE - this.#now.free)
  }

  /** Follows what the backend says while they are made. */
  connect(): Promise<() => void> {
    return this.#deps.events.onTexturesAhead((now) => (this.#now = now))
  }

  async refresh(): Promise<void> {
    try {
      this.#now = await this.#deps.commands.texturesAhead(this.#deps.settings.config as Config)
    } catch {
      // What was known stays.
    }
  }

  /** Begins, or goes on from where it was. */
  start(choice: 'large' | 'all'): Promise<void> {
    return this.#ask(async () => {
      await this.#deps.settings.flush()
      await this.#deps.commands.startTextures(this.#deps.settings.config as Config, choice === 'all')
    })
  }

  pause(): Promise<void> {
    return this.#ask(() => this.#deps.commands.pauseTextures())
  }

  remove(): Promise<void> {
    return this.#ask(async () => {
      await this.#deps.commands.deleteTextures(this.#deps.settings.config as Config)
    })
  }

  async #ask(what: () => Promise<void>): Promise<void> {
    if (this.#asked) return
    this.#asked = true
    try {
      await what()
    } finally {
      await this.refresh()
      this.#asked = false
    }
  }
}
