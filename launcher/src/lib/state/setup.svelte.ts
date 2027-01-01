import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { Hardware, Paths, RuntimeProgress, SavedLogs, SetupCheck } from '../backend/types'
import { t, tBackend } from '../i18n/index.svelte'
import type { Notify } from './notify'
import type { SettingsStore } from './settings.svelte'
import { releaseError } from './releaseError'
import { setupProblems } from './setupRules'
import { copyText, messageOf } from '../util'

export interface SetupDeps {
  commands: Pick<Commands, 'pcChecks' | 'pcFix' | 'cancelPcFix' | 'openLink' | 'copyInfo' | 'saveLogs' | 'openLogs'>
  events: Pick<Events, 'onPcFixProgress'>
  settings: Pick<SettingsStore, 'config' | 'values' | 'setLaunch' | 'setValue' | 'flush'>
  hardware: () => Hardware | null
  notify: Notify
  /** The messages the backend gave for saved paths it refused (first-run blockers). */
  pathErrors?: () => Partial<Record<keyof Paths, string>>
}

export interface FixResult {
  text: string
  failed: boolean
}

function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

/** Mirrors `pcsetup::recommended_preset` (Rust): console and texture detail by video memory (Series S with textures
 * two levels down under 7 GB, Series S up to 10 GB, Series X from 11 GB). */
export function recommendedPreset(hardware: Hardware | null): { console: string; texture: string } | null {
  const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
  if (gb <= 0) return null
  if (gb < 7) return { console: 'series-s', texture: '2 levels down' }
  if (gb < 11) return { console: 'series-s', texture: 'default' }
  return { console: 'series-x', texture: 'default' }
}

/** The page's own links are not fixes: "Fix all" leaves them to their buttons. */
const LINK_CHECKS: Readonly<Record<string, string>> = { gpu: 'mandy-releases', driver: 'nvidia-driver' }

/** The fixes that set Proton up (Linux): a download of minutes, with its progress and a Stop. */
const LONG_FIXES: ReadonlySet<string> = new Set(['runner', 'd3dcompiler', 'bc250'])

/** An ASRock BC-250 without a driver that draws the game (Linux): the player is asked before it is installed. */
export const DRIVER_CHECK = 'bc250'
/** The same row once Mandy's driver lies there: its button takes it away. "Fix all" leaves both to the player. */
export const DRIVER_REMOVE = 'bc250_own'
const DRIVER_FIXES: ReadonlySet<string> = new Set([DRIVER_CHECK, DRIVER_REMOVE])
/** Asked once by itself, whatever the answer: this PC's own, like the window's other marks. */
const DRIVER_ASKED_KEY = 'mandy.bc250Asked'

/** Why the driver was not changed: the codes of an update, in words that are true of a driver. */
function driverError(error: unknown): string {
  const message = messageOf(error)
  if (message.startsWith('[game-running] ')) return t('driver.game_running')
  if (message.startsWith('[unreachable] ')) return t('driver.unreachable')
  return releaseError(error)
}

function driverAsked(): boolean {
  try {
    return window.localStorage.getItem(DRIVER_ASKED_KEY) === '1'
  } catch {
    return false
  }
}

/** The PC checks (PC Setup), their fixes, and the help tools (copy info, save logs). */
export class SetupStore {
  #checks = $state<SetupCheck[]>([])
  #loading = $state(false)
  #busy = $state<string | null>(null)
  #results = $state<Record<string, FixResult>>({})
  #fixProgress = $state<RuntimeProgress | null>(null)
  /** Stop was pressed on the fix under way: the ones after it ("Fix all") are left too. */
  #stopped = $state(false)
  /** The question about the driver was asked before; its button in PC Setup asks it again (`#askingDriver`). */
  #driverAsked = $state(driverAsked())
  #askingDriver = $state(false)
  /** "Diagnostic mode" for the next PLAY and for copy and save logs. */
  diagnostic = $state(false)
  readonly #deps: SetupDeps
  /** The read in progress (with the follow-up it may owe), or null. */
  #running: Promise<void> | null = null
  /** A refresh was asked while a read ran: one more read follows it. */
  #again = false

  constructor(deps: SetupDeps) {
    this.#deps = deps
  }

  get checks(): SetupCheck[] {
    return this.#checks
  }

  get loading(): boolean {
    return this.#loading
  }

  /** The check being fixed, or null. */
  get busy(): string | null {
    return this.#busy
  }

  /** What the fix under way is doing, when it is one that says it; null otherwise. */
  get fixProgress(): RuntimeProgress | null {
    return this.#fixProgress
  }

  /** Stop was pressed, and the fix is ending. */
  get stopping(): boolean {
    return this.#stopped && this.#busy !== null
  }

  /** What each fix answered (Rust's text, or its message when it failed), by check id. */
  get results(): Readonly<Record<string, FixResult>> {
    return this.#results
  }

  get #driverOffered(): boolean {
    return this.#busy === null && this.#checks.some((c) => c.id === DRIVER_CHECK && c.fix)
  }

  /** Whether the launcher is to ask about the driver by itself: once, when the board is found. */
  get asksDriver(): boolean {
    return this.#driverOffered && !this.#driverAsked
  }

  /** Whether the player asked to be asked (`askDriver`). */
  get driverAskedFor(): boolean {
    return this.#driverOffered && this.#askingDriver
  }

  /** Its button in PC Setup. */
  askDriver(): void {
    this.#askingDriver = true
  }

  /** The player's answer: only a yes installs it, and one that came to nothing is asked for again at the next start. */
  async answerDriver(yes: boolean): Promise<void> {
    this.#askingDriver = false
    this.#driverAsked = true
    if (yes) await this.fix(DRIVER_CHECK)
    if (yes && this.#results[DRIVER_CHECK]?.failed) return
    try {
      window.localStorage.setItem(DRIVER_ASKED_KEY, '1')
    } catch {
      // Not kept: it is asked again at the next opening.
    }
  }

  /** First run: the game folder or leonida.exe is missing or was refused. */
  get needsSetup(): boolean {
    const errors = this.#deps.pathErrors?.() ?? {}
    return setupProblems(this.#deps.settings.config.paths, errors).length > 0
  }

  /** The checks that want something (warn or bad). */
  get problemCount(): number {
    return this.#checks.filter((c) => c.status === 'warn' || c.status === 'bad').length
  }

  /**
   * Runs the checks again; a failure raises an error notice and keeps the last answer. Asked while one runs, it is not
   * dropped: one more read follows that one (what changed meanwhile, a fix or a path, is read), and this resolves after it.
   */
  async refresh(): Promise<void> {
    if (this.#running) {
      this.#again = true
      return this.#running
    }
    this.#loading = true
    const run = (async () => {
      try {
        do {
          this.#again = false
          await this.#read()
        } while (this.#again)
      } finally {
        this.#loading = false
        this.#running = null
      }
    })()
    this.#running = run
    return run
  }

  async #read(): Promise<void> {
    try {
      const { config, values } = this.#deps.settings
      this.#checks = await this.#deps.commands.pcChecks(config, config.launch.console, values.texture_detail ?? '')
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.checks_failed'), body: messageOf(error) })
    }
  }

  /** The Check again button: the old fix results go, then the checks run. */
  async recheck(): Promise<void> {
    this.#results = {}
    await this.refresh()
  }

  /** Applies one fix, then checks again. Never rejects: a refusal comes back as its message (and is marked failed). */
  async fix(id: string): Promise<string> {
    this.#stopped = false
    const result = await this.#fix(id)
    await this.refresh()
    if (result && DRIVER_FIXES.has(id)) this.#sayDriver(result)
    return result?.text ?? ''
  }

  /** The yes may come from any page, and the row turns into the other one: a notice says how it went, the row only why it failed. */
  #sayDriver(result: FixResult): void {
    if (result.failed) {
      this.#deps.notify({ tone: 'error', title: t('driver.failed'), body: result.text })
      return
    }
    this.#results = Object.fromEntries(Object.entries(this.#results).filter(([id]) => !DRIVER_FIXES.has(id)))
    this.#deps.notify({ tone: 'info', title: result.text })
  }

  /** The fixes of every check that offers one, in the order of the list; the gpu and driver links and the BC-250's driver are left out. */
  async fixAll(): Promise<void> {
    const fixable = this.#checks.filter((c) => c.fix && !(c.id in LINK_CHECKS) && !DRIVER_FIXES.has(c.id))
    const failures: string[] = []
    let reboot = false
    this.#stopped = false
    for (const check of fixable) {
      const result = await this.#fix(check.id)
      if (result?.failed) failures.push(`${tBackend(check.title)}: ${result.text}`)
      else if (check.reboot) reboot = true
      if (this.#stopped) break
    }
    await this.refresh()
    if (this.#stopped && failures.length === 0) return
    if (failures.length > 0) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.fixes_failed'), body: failures.join('\n') })
    } else if (reboot) {
      // The restart is the player's to do: a warning stays until closed (information goes by itself after a few seconds).
      this.#deps.notify({ tone: 'warn', title: t('setup.notice.fixes_applied'), body: t('setup.notice.fixes_restart') })
    } else {
      this.#deps.notify({ tone: 'info', title: t('setup.notice.fixes_applied') })
    }
  }

  /** Stops the fix under way: what it was downloading is dropped, and its row offers it again. */
  async stopFix(): Promise<void> {
    if (this.#busy === null || this.#stopped) return
    this.#stopped = true
    try {
      await this.#deps.commands.cancelPcFix()
    } catch {
      // It goes on, and Stop can be pressed again.
      this.#stopped = false
    }
  }

  /** The PC info on the clipboard, for a help request. */
  async copyInfo(): Promise<void> {
    try {
      const text = await this.#deps.commands.copyInfo(this.#deps.settings.config, this.diagnostic)
      await copyText(text)
      this.#deps.notify({ tone: 'info', title: t('setup.notice.copied') })
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.copy_failed'), body: messageOf(error) })
    }
  }

  /**
   * Zips the logs after the settings are written. The notice says where; a failure raises an error notice and
   * rejects with the backend's message (the caller can ignore it: the user has been told).
   */
  async saveLogs(): Promise<SavedLogs> {
    let saved: SavedLogs
    try {
      await this.#deps.settings.flush()
      saved = await this.#deps.commands.saveLogs(this.#deps.settings.config, this.diagnostic)
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.logs_failed'), body: messageOf(error) })
      throw error
    }
    const file = baseName(saved.path)
    // Either way the player has a file to look at ("Check it before sharing"): a warning, which stays until closed.
    this.#deps.notify(
      saved.warning
        ? { tone: 'warn', title: t('setup.notice.logs_no_zip', { why: saved.warning, file }) }
        : { tone: 'warn', title: t('setup.notice.logs_saved', { file }) },
    )
    return saved
  }

  async openLogs(): Promise<void> {
    try {
      await this.#deps.commands.openLogs()
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.open_logs_failed'), body: messageOf(error) })
    }
  }

  /** One fix; null when the check only opens a page, or the player stopped it (nothing to report). */
  async #fix(id: string): Promise<FixResult | null> {
    this.#busy = id
    let result: FixResult | null
    let unlisten: (() => void) | undefined
    try {
      if (LONG_FIXES.has(id)) {
        unlisten = await this.#deps.events.onPcFixProgress((progress) => {
          if (this.#busy === id && progress.id === id) this.#fixProgress = progress
        })
      }
      const text = await this.#runFix(id)
      result = text === null ? null : { text, failed: false }
    } catch (error) {
      const text = DRIVER_FIXES.has(id) ? driverError(error) : messageOf(error)
      result = this.#stopped ? null : { text, failed: true }
    } finally {
      unlisten?.()
      this.#busy = null
      this.#fixProgress = null
    }
    if (result) this.#results = { ...this.#results, [id]: result }
    return result
  }

  async #runFix(id: string): Promise<string | null> {
    const { settings, commands } = this.#deps
    if (id === 'preset') {
      const preset = recommendedPreset(this.#deps.hardware())
      if (preset) {
        if (settings.config.launch.console !== preset.console) settings.setLaunch('console', preset.console)
        if (preset.texture !== 'default' && settings.values.texture_detail !== preset.texture) {
          settings.setValue('texture_detail', preset.texture)
          await settings.flush()
        }
      }
      return t('setup.notice.preset_applied')
    }
    const link = LINK_CHECKS[id]
    if (link) {
      await commands.openLink(link)
      return null
    }
    const said = await commands.pcFix(settings.config, id)
    if (id === DRIVER_CHECK) return t('driver.installed')
    if (id === DRIVER_REMOVE) return t('driver.removed')
    return said
  }
}
