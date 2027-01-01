import type { Commands } from '../backend/commands'
import type { CardTextures, Config } from '../backend/types'
import { DIRECTSTORAGE_PACKAGE } from '../settings/rules'
import type { RuntimesStore } from './runtimes.svelte'
import type { SettingsStore } from './settings.svelte'

export interface CardTexturesDeps {
  commands: Pick<Commands, 'cardTextures' | 'clearCardTextures'>
  settings: Pick<SettingsStore, 'config' | 'flush' | 'setLaunch'>
  runtimes: Pick<RuntimesStore, 'packages' | 'checked' | 'busy' | 'refresh' | 'install'>
}

/** The cache of textures the card unpacks itself: what there is of it, and the files of Microsoft's it needs. */
export class CardTexturesStore {
  #now = $state.raw<CardTextures | null>(null)
  #asked = $state(false)
  readonly #deps: CardTexturesDeps

  constructor(deps: CardTexturesDeps) {
    this.#deps = deps
  }

  /** What there is on this PC; null until it was looked for. */
  get now(): CardTextures | null {
    return this.#now
  }

  get offered(): boolean {
    return this.#now?.there === true
  }

  get asked(): boolean {
    return this.#asked
  }

  /** It is wanted, and Microsoft's files are not there, or are others: the game then reads its own files, as ever. */
  get lacksFiles(): boolean {
    const { runtimes, settings } = this.#deps
    if (settings.config.launch.cardTextures === 'no' || !runtimes.checked) return false
    return runtimes.packages.some((p) => p.id === DIRECTSTORAGE_PACKAGE && p.status !== 'Verified')
  }

  async refresh(): Promise<void> {
    try {
      this.#now = await this.#deps.commands.cardTextures(this.#deps.settings.config as Config)
    } catch {
      // What was known stays.
    }
  }

  /** Brings Microsoft's files if they are missing. What goes wrong is the install's own notice, and a button stays. */
  async fetch(): Promise<void> {
    const { runtimes, settings } = this.#deps
    if (!runtimes.checked) await runtimes.refresh()
    if (this.lacksFiles && !runtimes.busy && settings.config.paths.leonidaExe) await runtimes.install(DIRECTSTORAGE_PACKAGE)
  }

  /** Another folder for it; empty: the usual one. What is in the one before stays there. */
  async move(folder: string): Promise<void> {
    this.#deps.settings.setLaunch('cardTexturesDir', folder)
    await this.#deps.settings.flush()
    await this.refresh()
  }

  async clear(): Promise<void> {
    if (this.#asked) return
    this.#asked = true
    try {
      await this.#deps.commands.clearCardTextures(this.#deps.settings.config as Config)
    } finally {
      await this.refresh()
      this.#asked = false
    }
  }
}
