import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type {
  Config,
  ModProfileAction,
  ModProgress,
  ModChanges,
  ModRelease,
  ModSetting,
  ModSheet,
  ModStatus,
  ModsOutcome,
  ModsReport,
} from '../backend/types'
import { t, tBackend } from '../i18n/index.svelte'
import type { Notify } from './notify'
import { messageOf } from '../util'
import { refusal } from './refusal'

export interface ModsDeps {
  commands: Pick<
    Commands,
    | 'modsStatus'
    | 'installMod'
    | 'modChanges'
    | 'forgetModChanges'
    | 'removeMod'
    | 'importMod'
    | 'adoptMod'
    | 'openModPage'
    | 'checkModRelease'
    | 'switchMods'
    | 'modProfile'
    | 'saveModOrder'
    | 'backToGoodMods'
    | 'modsFailureSeen'
    | 'modSettings'
    | 'saveModSettings'
    | 'undoModChange'
    | 'modVersionBack'
    | 'clearModHistory'
  >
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
  #preview = $state.raw<{ mod: ModStatus; changes: ModChanges } | null>(null)
  #answer: ((yes: boolean) => void) | null = null
  #progress = $state<ModProgress | null>(null)
  /** The mod the player asked for while it is done, with what it runs on before it; null when none is. */
  #asked = $state<{ id: string; chain: ModStatus[] } | null>(null)
  /** What was found of a mod's releases, by its id; `checking` meanwhile. Asked on the player's click only. */
  #releases = $state<Record<string, ModRelease | 'checking'>>({})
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

  /** The mod the player asked for, and every mod it takes, in the order they are done; null when nothing is under way. */
  get asked(): { id: string; chain: ModStatus[] } | null {
    return this.#asked
  }

  /** The download in progress (the backend's events); null when none is. */
  get progress(): ModProgress | null {
    return this.#progress
  }

  /** What an update or a repair would change, which waits for the player's answer. */
  get preview(): { mod: ModStatus; changes: ModChanges } | null {
    return this.#preview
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

  /**
   * Installs, updates or repairs a mod: only on the player's click, never for a mod the catalogue has no hash for.
   * `false` when it could not be done.
   */
  async install(id: string): Promise<boolean> {
    const mod = this.#report?.mods.find((m) => m.id === id)
    if (!mod || mod.pending) return false
    // Over one that is there, the player sees first which files change.
    let digest: string | null = null
    if (mod.state !== 'notInstalled') {
      digest = await this.#agreed(mod)
      if (digest === null) return false
    }
    return this.#change(id, (exe) => this.#deps.commands.installMod(exe, id, digest), {
      done: t('mods.notice.installed', { name: mod.name }),
      failed: t('mods.notice.install_failed', { name: mod.name }),
    })
  }

  /** The player's answer to `preview`. */
  answer(yes: boolean): void {
    this.#answer?.(yes)
  }

  /** Downloads `mod` and asks the player about what it changes: the digest to install it by; null for no, or when it could not be done. */
  async #agreed(mod: ModStatus): Promise<string | null> {
    if (this.#preview) return null
    let changes: ModChanges | null = null
    const failed = t('mods.notice.install_failed', { name: mod.name })
    const looked = await this.#during(mod.id, failed, async (exe) => {
      changes = await this.#deps.commands.modChanges(exe, mod.id)
    })
    if (!looked || !changes) return null
    const shown: ModChanges = changes
    this.#preview = { mod, changes: shown }
    const yes = await new Promise<boolean>((resolve) => (this.#answer = resolve))
    this.#preview = null
    this.#answer = null
    if (yes) return shown.digest
    await this.#deps.commands.forgetModChanges().catch(() => undefined)
    return null
  }

  /**
   * Installs mod `id`, or makes the one that is there work (`itself` false): the mods of `first`, which it runs on, are
   * installed or turned on before it, one after the other. `false` as soon as one could not be done.
   */
  async bring(id: string, first: readonly ModStatus[], itself: boolean): Promise<boolean> {
    const own = this.#report?.mods.filter((m) => itself && m.id === id) ?? []
    if (this.blocked !== null || this.#asked) return false
    const chain = [...first, ...own]
    this.#asked = { id, chain }
    try {
      for (const mod of chain) {
        const turnOn = mod.off && mod.id !== id
        if (!(turnOn ? await this.toggle(mod.files, true) : await this.install(mod.id))) return false
      }
      return true
    } finally {
      this.#asked = null
    }
  }

  /** Puts the mod the player was shown (`ModImportStore`) in the folder; `false` when it could not be done. */
  async import(name: string, digest: string): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.importMod(exe, digest), {
      done: t('mods.import.done', { name }),
      failed: t('mods.import.failed', { name }),
    })
  }

  /** The mod `name`, which the player put there by hand (`files`), is the launcher's from now on. */
  async adopt(name: string, files: string[]): Promise<void> {
    await this.#change('', (exe) => this.#deps.commands.adoptMod(exe, files), {
      done: t('mods.import.adopted', { name }),
      body: t('mods.import.adopted_body'),
      failed: t('mods.import.adopt_failed', { name }),
    })
  }

  async remove(id: string): Promise<void> {
    const mod = [...(this.#report?.mods ?? []), ...(this.#report?.imported ?? [])].find((m) => m.id === id)
    if (!mod) return
    await this.#change(id, (exe) => this.#deps.commands.removeMod(exe, id), {
      done: t('mods.notice.removed', { name: mod.name }),
      failed: t('mods.notice.remove_failed', { name: mod.name }),
    })
  }

  /** Turns mods of the folder on or off; the switch itself says it is done. `false` when it could not be done. */
  async toggle(files: string[], on: boolean): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.switchMods(exe, files, on), {
      failed: t('mods.notice.switch_failed'),
    })
  }

  /** Makes, chooses, renames or deletes a profile; `false` when it could not be done. */
  async profile(action: ModProfileAction): Promise<boolean> {
    const active = this.#report?.profiles?.active
    if (active === undefined) return false
    return this.#change('', (exe) => this.#deps.commands.modProfile(exe, action, active), {
      failed: t('mods.notice.profile_failed'),
    })
  }

  /** Makes `names` the order the game loads the files in; null: by name again. */
  async saveOrder(names: string[] | null): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.saveModOrder(exe, names), { failed: t('mods.order.failed') })
  }

  /** Turns on the mods of the last game that ended well, and the others off. */
  async backToGood(): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.backToGoodMods(exe), {
      done: t('mods.undo.done'),
      failed: t('mods.recovery.good_failed'),
    })
  }

  /** What is offered after a game that ended with an error was answered: it is not offered again for that game. */
  async failureSeen(): Promise<void> {
    const report = this.#report
    if (report) this.#report = { ...report, recovery: { ...report.recovery, failed: false } }
    try {
      await this.#deps.commands.modsFailureSeen(this.#deps.config().paths.leonidaExe)
    } catch {
      // It is offered once more at the next start: nothing to tell the player.
    }
  }

  /** The settings of mod `name`, which the game loads by `files`; null when they could not be read, which is said. */
  async settingsOf(name: string, files: string[]): Promise<ModSheet[] | null> {
    try {
      return await this.#deps.commands.modSettings(this.#deps.config().paths.leonidaExe, files)
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('mods.settings.unread', { name }), body: refusal(error) })
      return null
    }
  }

  /** Writes `changes` into one of its files; `false` when that could not be done: another one by now, for one. */
  async saveSettings(name: string, files: string[], sheet: ModSheet, changes: ModSetting[]): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.saveModSettings(exe, files, sheet, changes), {
      done: t('mods.settings.saved', { name }),
      failed: t('mods.settings.failed', { name }),
    })
  }

  /** Takes the last change back; the notice says it, as what changed may be in another section. */
  async undo(): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.undoModChange(exe), {
      done: t('mods.undo.done'),
      failed: t('mods.undo.failed'),
    })
  }

  /** Puts the version of mod `id` from before its last update back. */
  async goBack(id: string, name: string): Promise<boolean> {
    return this.#change(id, (exe) => this.#deps.commands.modVersionBack(exe, id), {
      done: t('mods.versions.done', { name }),
      failed: t('mods.versions.failed', { name }),
    })
  }

  /** Empties what is kept for those two: the mods stay as they are. */
  async clearHistory(): Promise<boolean> {
    return this.#change('', (exe) => this.#deps.commands.clearModHistory(exe), { failed: t('mods.kept.failed') })
  }

  /** What is known of the latest release of mod `id`; null when it was not asked. */
  release(id: string): ModRelease | 'checking' | null {
    return this.#releases[id] ?? null
  }

  /** Asks the mod's own repository for its latest release: that one mod, on the player's click. */
  async checkRelease(id: string): Promise<void> {
    const mod = this.#report?.mods.find((m) => m.id === id)
    if (!mod || this.#releases[id] === 'checking') return
    this.#releases = { ...this.#releases, [id]: 'checking' }
    try {
      const release = await this.#deps.commands.checkModRelease(this.#deps.config().paths.leonidaExe, id)
      this.#releases = { ...this.#releases, [id]: release }
    } catch (error) {
      this.#releases = Object.fromEntries(Object.entries(this.#releases).filter(([key]) => key !== id))
      const title = t('mods.release.failed', { name: mod.name })
      this.#deps.notify({ tone: 'error', title, body: tBackend(messageOf(error)) })
    }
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
    notices: { done?: string; body?: string; failed: string },
  ): Promise<boolean> {
    return this.#during(id, notices.failed, async (exe) => {
      const outcome = await work(exe)
      this.#report = outcome.report
      if (notices.done !== undefined) {
        this.#deps.notify(
          outcome.kept.length > 0
            ? { tone: 'info', title: notices.done, body: t('mods.notice.kept', { files: outcome.kept.join(', ') }) }
            : { tone: 'info', title: notices.done, ...(notices.body ? { body: notices.body } : {}) },
        )
      }
    })
  }

  /** Does `work` for mod `id`, one at a time, its progress followed; an error is told under the title `failure`. */
  async #during(id: string, failure: string, work: (leonidaExe: string) => Promise<void>): Promise<boolean> {
    if (this.blocked !== null) return false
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
      await work(leonidaExe)
    } catch (error) {
      failed = true
      this.#deps.notify({ tone: 'error', title: failure, body: refusal(error) })
    } finally {
      unlisten?.()
      this.#working = null
      this.#progress = null
    }
    if (failed) await this.refresh()
    return !failed
  }
}
