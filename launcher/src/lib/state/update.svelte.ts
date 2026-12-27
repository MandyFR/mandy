import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { Config } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notify } from './notify'
import type { UpdateState } from './playScreen'
import { releaseError, sitesSilent } from './releaseError'

export interface UpdateDeps {
  commands: Pick<Commands, 'checkUpdate' | 'installUpdate'>
  events: Pick<Events, 'onUpdateProgress'>
  config: () => Config
  /** A game, shader or profile run is active: the update waits. */
  processActive: () => boolean
  /** Runtimes are installing: the update waits. */
  runtimeBusy: () => boolean
  /** The files are in, with this leonida.exe, and this launcher goes on (Linux). */
  installed: (leonidaExe: string, version: string) => Promise<void>
  /** Says why an install has to wait (the update stays on offer). */
  notify: Notify
}

/** The key of the notice that says why an install waits: a refusal said again replaces it. */
const REFUSED = 'update.refused'

/** The launcher's own update: the check, then the download and install (the app restarts when it ends). */
const HOUR = 60 * 60 * 1000

export class UpdateStore {
  #state = $state<UpdateState>({ kind: 'idle' })
  readonly #deps: UpdateDeps
  #following = false

  constructor(deps: UpdateDeps) {
    this.#deps = deps
  }

  get state(): UpdateState {
    return this.#state
  }

  /** Ignored while a check or an install is on. */
  async check(): Promise<void> {
    if (this.#state.kind === 'checking' || this.#state.kind === 'installing') return
    this.#state = { kind: 'checking' }
    try {
      const info = await this.#deps.commands.checkUpdate()
      this.#state = info.updateAvailable ? { kind: 'available', info } : { kind: 'up-to-date' }
    } catch (error) {
      const message = releaseError(error)
      this.#state = sitesSilent(error) ? { kind: 'failed', message, silent: true } : { kind: 'failed', message }
    }
  }

  /** A launcher left open is told of a release that comes out: asked again each hour, with nothing shown until there is one. */
  follow(): void {
    if (this.#following) return
    this.#following = true
    setInterval(() => void this.again(), HOUR)
  }

  /** Nothing is on offer and nothing is on; a check without a network counts, or that launcher would never ask again. */
  #quiet(): boolean {
    return this.#state.kind === 'up-to-date' || this.#state.kind === 'failed'
  }

  async again(): Promise<void> {
    if (!this.#quiet() || this.#deps.processActive()) return
    try {
      const info = await this.#deps.commands.checkUpdate()
      if (info.updateAvailable && this.#quiet()) this.#state = { kind: 'available', info }
    } catch {
      // In an hour, or at a click.
    }
  }

  /**
   * Ignored while a check or an install is on. While a run is active or runtimes install it waits: the update stays on
   * offer and a notice says why. After a good start the state stays `installing` where the launcher restarts. On Linux
   * it goes on.
   */
  async install(): Promise<void> {
    if (this.#state.kind === 'checking' || this.#state.kind === 'installing') return
    if (this.#deps.processActive()) {
      this.#deps.notify({ tone: 'warn', title: t('update.error.process_running'), key: REFUSED })
      return
    }
    if (this.#deps.runtimeBusy()) {
      this.#deps.notify({ tone: 'warn', title: t('update.error.runtime_busy'), key: REFUSED })
      return
    }
    this.#state = { kind: 'installing', progress: null }
    let unlisten: (() => void) | undefined
    try {
      unlisten = await this.#deps.events.onUpdateProgress((progress) => {
        if (this.#state.kind === 'installing') this.#state = { kind: 'installing', progress }
      })
      const info = await this.#deps.commands.installUpdate(this.#deps.config().paths.leonidaExe)
      if (info.installed === undefined) return
      await this.#deps.installed(info.installed, info.latestVersion)
      this.#state = { kind: 'up-to-date' }
    } catch (error) {
      this.#state = { kind: 'failed', message: releaseError(error) }
    } finally {
      unlisten?.()
    }
  }
}
