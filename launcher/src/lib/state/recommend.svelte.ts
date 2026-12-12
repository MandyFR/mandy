import type { Commands } from '../backend/commands'
import type { Config, RecommendLine, RecommendReport } from '../backend/types'
import type { SettingsStore } from './settings.svelte'
import { messageOf } from '../util'

export interface RecommendDeps {
  commands: Pick<Commands, 'recommend'>
  config: () => Config
  settings: Pick<SettingsStore, 'setLaunch'>
  /** A game or another process runs, or a start is under way: an answer waits (#3723). */
  runActive: () => boolean
}

export class RecommendStore {
  #report = $state<RecommendReport | null>(null)
  #busy = $state(false)
  #error = $state<string | null>(null)
  #request = 0
  readonly #deps: RecommendDeps

  constructor(deps: RecommendDeps) {
    this.#deps = deps
  }

  /** The settings that work best on this PC beside what is set now; null hides the card. */
  get report(): RecommendReport | null {
    return this.#report
  }

  get busy(): boolean {
    return this.#busy
  }

  /**
   * Why the last apply or decline failed: the backend's message (leonida.exe's last stderr line, or the 20 s limit).
   * The report is read again after a failure: an answer stopped at the limit may have written part of the file.
   */
  get error(): string | null {
    return this.#error
  }

  async refresh(): Promise<void> {
    const request = ++this.#request
    const config = this.#deps.config()
    let next: RecommendReport | null = null
    if (config.paths.leonidaExe && config.paths.gameDir) {
      try {
        next = await this.#deps.commands.recommend(config, 'read')
      } catch {
        next = null
      }
    }
    if (request === this.#request) this.#report = next
  }

  /**
   * The backend writes settings.ini; the launcher's own options among the lines are set here too. Not while a run is
   * active: a running game writes the file back when it quits.
   */
  async apply(): Promise<void> {
    const report = this.#report
    if (this.#busy || !report || this.#deps.runActive()) return
    this.#busy = true
    this.#error = null
    try {
      const answered = await this.#deps.commands.recommend(this.#deps.config(), 'apply')
      this.#applyLauncherOptions(report.settings)
      this.#settle(answered)
    } catch (error) {
      this.#error = messageOf(error)
      await this.refresh()
    } finally {
      this.#busy = false
    }
  }

  async decline(): Promise<void> {
    if (this.#busy || !this.#report || this.#deps.runActive()) return
    this.#busy = true
    this.#error = null
    try {
      await this.#deps.commands.recommend(this.#deps.config(), 'decline')
      this.#settle(null)
    } catch (error) {
      this.#error = messageOf(error)
      await this.refresh()
    } finally {
      this.#busy = false
    }
  }

  /** The report an apply or a decline left: a read still in flight was asked before it and must not replace it. */
  #settle(report: RecommendReport | null): void {
    this.#request++
    this.#report = report
  }

  /**
   * The launcher's own options among the proposed lines (console, budgets): the launcher passes them on the command
   * line, which wins over the settings file, so they are set here too.
   */
  #applyLauncherOptions(lines: RecommendLine[]): void {
    const { settings } = this.#deps
    for (const line of lines) {
      if (!line.change || !line.launcher_option) continue
      if (line.launcher_option === 'console') {
        settings.setLaunch('console', line.proposed)
      } else if (line.launcher_option === 'stream_budget' || line.launcher_option === 'card_budget') {
        const mb = Number.parseInt(line.proposed, 10)
        settings.setLaunch(
          line.launcher_option === 'stream_budget' ? 'streamBudget' : 'cardBudget',
          Number.isFinite(mb) ? mb : null,
        )
      }
    }
  }
}
