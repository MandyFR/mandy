import type { Commands } from '../backend/commands'
import type { Config, Hardware, NativeEngine } from '../backend/types'
import { nativeByDefault } from '../settings/rules'
import { onMac } from '../util'
import type { SettingsStore } from './settings.svelte'

/** `LaunchOptions.engine`: the usual engine, or the native one. */
export const NATIVE = 'native'
export const USUAL = 'usual'

export interface EngineDeps {
  commands: Pick<Commands, 'nativeEngine' | 'clearShaderCache'>
  settings: Pick<SettingsStore, 'config' | 'setLaunch' | 'flush'>
}

/**
 * Which engine PLAY starts. Until the player chooses, the native one on the cards it is good on (`settle`), else the
 * usual one. Turned on by hand, it goes on after the box that says what it lacks, what its first start costs and where
 * the saves are kept (`asking`, `NativePrompt.svelte`).
 */
export class EngineStore {
  /** What is known of the native engine on this PC; null until it was looked for. */
  #known = $state.raw<NativeEngine | null>(null)
  #asking = $state(false)
  #request = 0
  readonly #deps: EngineDeps

  constructor(deps: EngineDeps) {
    this.#deps = deps
  }

  /** PLAY starts the native engine. */
  get native(): boolean {
    return this.#deps.settings.config.launch.engine === NATIVE
  }

  /** The window says that the native engine is chosen: not on a Mac, where there is no other. */
  get marked(): boolean {
    return this.native && !onMac()
  }

  /** It was picked for the card, not by the player. */
  get picked(): boolean {
    return this.native && !this.#deps.settings.config.launch.engineChosen
  }

  /**
   * Picks the native engine for a card it is good on, while the player has chosen none. Where it left something on this PC
   * already, the engine there is now is the player's: who went back to the usual one stays there.
   */
  settle(hardware: Hardware | null): void {
    if (this.#deps.settings.config.launch.engineChosen || !this.#known?.there) return
    if (this.made > 0) this.#deps.settings.setLaunch('engineChosen', true)
    else if (!this.native && nativeByDefault(hardware)) this.#deps.settings.setLaunch('engine', NATIVE)
  }

  /** The choice is shown: its programs are there, or it was chosen while they were. A Mac has no other engine. */
  get offered(): boolean {
    if (onMac()) return false
    return this.#known?.there === true || this.native
  }

  /** The last update went on without its programs. */
  get leftOut(): boolean {
    return this.#known?.there === false && this.#known.leftOut === true
  }

  /** A newer one waits for its place: Windows refused a file, and the next start of the launcher tries again. */
  get held(): boolean {
    return this.#known?.there === false && !this.leftOut && this.#known.held === true
  }

  /** It was here, and its program went after that. */
  get gone(): boolean {
    return this.#known?.there === false && !this.leftOut && !this.held && this.#known.gone === true
  }

  /** The bytes it made on this PC. */
  get made(): number {
    return this.#known?.made ?? 0
  }

  /** The folder with the copies of the saves it makes. */
  get copies(): string {
    return this.#known?.copies ?? ''
  }

  /** The box is up. */
  get asking(): boolean {
    return this.#asking
  }

  /** Looks for it again; a failure keeps what was known. */
  async refresh(): Promise<void> {
    const request = ++this.#request
    try {
      const known = await this.#deps.commands.nativeEngine(this.#deps.settings.config as Config)
      if (request === this.#request) this.#known = known
    } catch {
      // What was known stays.
    }
  }

  choose(engine: string): void {
    if (engine !== NATIVE) this.#set(USUAL)
    else if (!this.native) this.#asking = true
  }

  /** The box's answer. */
  answer(yes: boolean): void {
    this.#asking = false
    if (yes) this.#set(NATIVE)
  }

  #set(engine: string): void {
    const { launch } = this.#deps.settings.config
    if (!launch.engineChosen) this.#deps.settings.setLaunch('engineChosen', true)
    if (launch.engine !== engine) this.#deps.settings.setLaunch('engine', engine)
  }
}
