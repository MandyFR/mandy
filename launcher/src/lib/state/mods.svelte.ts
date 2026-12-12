import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { Config, ModProgress, ModsOutcome, ModsReport } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notify } from './notify'
import { messageOf } from '../util'

export interface ModsDeps {
  commands: Pick<Commands, 'modsStatus' | 'installMod' | 'removeMod' | 'openModPage'>
  events: Pick<Events, 'onModProgress'>
  config: () => Config
  /** A game, shader or profile run is active: the mods folder is in use, nothing changes in it. */
  processActive: () => boolean
  /** The runtime packages are installing (the backend does one installation at a time). */
  runtimesBusy: () => boolean
  notify: Notify
}

/** The Mods page's catalogue and the mods folder of leonida.exe: status, install, update, repair, remove. */
export class ModsStore {
  #report = $state<ModsReport | null>(null)
  #loading = $state(false)
  /** The mod being installed or removed; null when none is. */
  #working = $state<string | null>(null)
  #progress = $state<ModProgress | null>(null)
  /** A status answer is only taken when no newer request or change has started since. */
  #request = 0
  readonly #deps: ModsDeps

  constructor(deps: ModsDeps) {
    this.#deps = deps
  }

  get report(): ModsReport | null {
    return this.#report
  }

  get loading(): boolean {
    return this.#loading
  }

  /** The id of the mod an install or a removal is working on. */
  get working(): string | null {
    return this.#working
  }

  get busy(): boolean {
    return this.#working !== null
  }

  /** The download in progress (the backend's events); null when none is. */
  get progress(): ModProgress | null {
    return this.#progress
  }

  /** Why nothing can change in the mods folder now; null when it can. */
  get blocked(): 'no-exe' | 'running' | 'busy' | null {
    if (!this.#deps.config().paths.leonidaExe) return 'no-exe'
    if (this.#deps.processActive()) return 'running'
    if (this.busy || this.#deps.runtimesBusy()) return 'busy'
    return null
  }

  /** Reads the catalogue and the mods folder again; a failure raises an error notice and keeps the last answer. */
  async refresh(): Promise<void> {
    const request = ++this.#request
    const leonidaExe = this.#deps.config().paths.leonidaExe
    if (!leonidaExe) return
    this.#loading = true
    try {
      const next = await this.#deps.commands.modsStatus(leonidaExe)
      if (request === this.#request) this.#report = next
    } catch (error) {
      if (request === this.#request) {
        this.#deps.notify({ tone: 'error', title: t('mods.notice.status_failed'), body: messageOf(error) })
      }
    } finally {
      if (request === this.#request) this.#loading = false
    }
  }

  /** Installs, updates or repairs a mod: only on the player's click, never for a mod the catalogue has no hash for. */
  async install(id: string): Promise<void> {
    const mod = this.#report?.mods.find((m) => m.id === id)
    if (!mod || mod.pending) return
    await this.#change(id, (exe) => this.#deps.commands.installMod(exe, id), {
      done: t('mods.notice.installed', { name: mod.name }),
      failed: t('mods.notice.install_failed', { name: mod.name }),
    })
  }

  async remove(id: string): Promise<void> {
    const mod = this.#report?.mods.find((m) => m.id === id)
    if (!mod) return
    await this.#change(id, (exe) => this.#deps.commands.removeMod(exe, id), {
      done: t('mods.notice.removed', { name: mod.name }),
      failed: t('mods.notice.remove_failed', { name: mod.name }),
    })
  }

  /** Opens the mod's official repository; a failure raises an error notice. */
  async openPage(id: string): Promise<void> {
    try {
      await this.#deps.commands.openModPage(id)
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('mods.notice.link_failed'), body: messageOf(error) })
    }
  }

  async #change(
    id: string,
    work: (leonidaExe: string) => Promise<ModsOutcome>,
    notices: { done: string; failed: string },
  ): Promise<void> {
    if (this.blocked !== null) return
    const leonidaExe = this.#deps.config().paths.leonidaExe
    this.#working = id
    this.#request++
    this.#loading = false
    let unlisten: (() => void) | undefined
    let failed = false
    try {
      unlisten = await this.#deps.events.onModProgress((progress) => {
        if (this.#working === progress.id) this.#progress = progress
      })
      const outcome = await work(leonidaExe)
      this.#report = outcome.report
      this.#deps.notify(
        outcome.kept.length > 0
          ? { tone: 'info', title: notices.done, body: t('mods.notice.kept', { files: outcome.kept.join(', ') }) }
          : { tone: 'info', title: notices.done },
      )
    } catch (error) {
      failed = true
      this.#deps.notify({ tone: 'error', title: notices.failed, body: messageOf(error) })
    } finally {
      unlisten?.()
      this.#working = null
      this.#progress = null
    }
    if (failed) await this.refresh()
  }
}
