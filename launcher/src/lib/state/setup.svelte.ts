import type { Commands } from '../backend/commands'
import type { Hardware, Paths, SavedLogs, SetupCheck } from '../backend/types'
import { t, tBackend } from '../i18n/index.svelte'
import type { Notify } from './notify'
import type { SettingsStore } from './settings.svelte'
import { setupProblems } from './setupRules'
import { messageOf } from '../util'

export interface SetupDeps {
  commands: Pick<Commands, 'pcChecks' | 'pcFix' | 'openLink' | 'copyInfo' | 'saveLogs' | 'openLogs'>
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

/**
 * Mirrors `pcsetup::recommended_preset` (Rust): console, texture detail and upscaler mode by video memory. From 12 GB,
 * Series X with the upscaler in Quality (rendered at 2/3 of the output, as on the console); between 11 and 12 GB,
 * nothing. "default" leaves a part as it is.
 */
export function recommendedPreset(
  hardware: Hardware | null,
): { console: string; texture: string; upscalerMode: string } | null {
  const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
  if (gb <= 0) return null
  if (gb < 7) return { console: 'series-s', texture: '2 levels down', upscalerMode: 'default' }
  if (gb < 11) return { console: 'series-s', texture: 'default', upscalerMode: 'default' }
  if (gb < 12) return null
  return { console: 'series-x', texture: 'default', upscalerMode: 'quality' }
}

/** The page's own links are not fixes: "Fix all" leaves them to their buttons. */
const LINK_CHECKS: Readonly<Record<string, string>> = { gpu: 'mandy-releases', driver: 'nvidia-driver' }

/** The PC checks (PC Setup), their fixes, and the help tools (copy info, save logs). */
export class SetupStore {
  #checks = $state<SetupCheck[]>([])
  #loading = $state(false)
  #busy = $state<string | null>(null)
  #results = $state<Record<string, FixResult>>({})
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

  /** What each fix answered (Rust's text, or its message when it failed), by check id. */
  get results(): Readonly<Record<string, FixResult>> {
    return this.#results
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
      this.#checks = await this.#deps.commands.pcChecks(
        config,
        config.launch.console,
        values.texture_detail ?? '',
        values.upscaler_mode ?? '',
      )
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
    const result = await this.#fix(id)
    await this.refresh()
    return result?.text ?? ''
  }

  /** The fixes of every check that offers one, in the order of the list; the gpu and driver links are left out. */
  async fixAll(): Promise<void> {
    const fixable = this.#checks.filter((c) => c.fix && !(c.id in LINK_CHECKS))
    const failures: string[] = []
    let reboot = false
    for (const check of fixable) {
      const result = await this.#fix(check.id)
      if (result?.failed) failures.push(`${tBackend(check.title)}: ${result.text}`)
      else if (check.reboot) reboot = true
    }
    await this.refresh()
    if (failures.length > 0) {
      this.#deps.notify({ tone: 'error', title: t('setup.notice.fixes_failed'), body: failures.join('\n') })
    } else if (reboot) {
      // The restart is the player's to do: a warning stays until closed (information goes by itself after a few seconds).
      this.#deps.notify({ tone: 'warn', title: t('setup.notice.fixes_applied'), body: t('setup.notice.fixes_restart') })
    } else {
      this.#deps.notify({ tone: 'info', title: t('setup.notice.fixes_applied') })
    }
  }

  /** The PC info on the clipboard, for a help request. */
  async copyInfo(): Promise<void> {
    try {
      const text = await this.#deps.commands.copyInfo(this.#deps.settings.config, this.diagnostic)
      await navigator.clipboard.writeText(text)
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

  /** One fix; null when the check only opens a page (nothing to report). */
  async #fix(id: string): Promise<FixResult | null> {
    this.#busy = id
    let result: FixResult | null
    try {
      const text = await this.#runFix(id)
      result = text === null ? null : { text, failed: false }
    } catch (error) {
      result = { text: messageOf(error), failed: true }
    } finally {
      this.#busy = null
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
        let written = false
        if (preset.texture !== 'default' && settings.values.texture_detail !== preset.texture) {
          settings.setValue('texture_detail', preset.texture)
          written = true
        }
        // Only here, on Apply: a player who set another mode keeps it until they click.
        if (preset.upscalerMode !== 'default' && settings.values.upscaler_mode !== preset.upscalerMode) {
          settings.setValue('upscaler_mode', preset.upscalerMode)
          written = true
        }
        if (written) await settings.flush()
      }
      return t('setup.notice.preset_applied')
    }
    const link = LINK_CHECKS[id]
    if (link) {
      await commands.openLink(link)
      return null
    }
    return await commands.pcFix(settings.config, id)
  }
}
