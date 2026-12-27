import type { Commands } from '../backend/commands'
import type { BugReport, Config, MyReport, SentReport, WrittenBack } from '../backend/types'
import { messageOf } from '../util'
import type { RunState } from './run'

export interface ReportDeps {
  commands: Pick<Commands, 'prepareReport' | 'sendReport' | 'saveReport' | 'myReports' | 'myReportsSeen' | 'writeBack'>
  config: () => Config
  diagnostic: () => boolean
  /** Settings still being written: the report says the ones the player has. */
  flush: () => Promise<void>
}

type Failed = Extract<RunState, { kind: 'failed' }>

/** How the last press of Send went; `error` is one the backend could not even try. */
export type Outcome = SentReport['kind'] | 'error'

/**
 * A bug report from the player to the team: on the crash they were just told of, or by hand from PC SETUP. The window
 * shows what is in it; it leaves on a press of Send only, and what the player wrote is kept until it arrived.
 */
export class ReportStore {
  #open = $state(false)
  /** The crash it is about; null for one made by hand. */
  #about = $state.raw<Failed | null>(null)
  #report = $state.raw<BugReport | null>(null)
  #error = $state<string | null>(null)
  #sending = $state(false)
  #outcome = $state<Outcome | null>(null)
  #number = $state<number | null>(null)
  #saved = $state<string | null>(null)
  #sentFor = $state.raw<Failed | null>(null)
  #mine = $state.raw<MyReport[]>([])
  #view = $state<'new' | 'mine'>('new')
  said = $state('')
  /** Counts the openings: an answer to an earlier one is not this one's. */
  #turn = 0
  readonly #deps: ReportDeps

  constructor(deps: ReportDeps) {
    this.#deps = deps
  }

  get open(): boolean {
    return this.#open
  }

  /** It is about a crash, not made by hand. */
  get crash(): boolean {
    return this.#about !== null
  }

  /** What would be sent; null while it is being made. */
  get report(): BugReport | null {
    return this.#report
  }

  /** Why there is none to send. */
  get error(): string | null {
    return this.#error
  }

  get sending(): boolean {
    return this.#sending
  }

  get outcome(): Outcome | null {
    return this.#outcome
  }

  /** Its number, by which the player finds it, once it arrived. */
  get number(): number | null {
    return this.#number
  }

  /** The file it was saved in. */
  get saved(): string | null {
    return this.#saved
  }

  /** The report on this crash arrived: it is not offered twice. */
  sentFor(run: Failed): boolean {
    return this.#sentFor === run
  }

  /** The reports this player sent, the newest first. */
  get mine(): MyReport[] {
    return this.#mine
  }

  /** How many of them the team did something of since the player last looked. */
  get news(): number {
    return this.#mine.filter((report) => report.news).length
  }

  /** What the window shows: a new report, or those already sent. */
  get view(): 'new' | 'mine' {
    return this.#view
  }

  /** Reads them, and with `ask` where the team is with them: at the start, and as the window opens. Never rejects. */
  async follow(ask: boolean): Promise<void> {
    try {
      this.#mine = await this.#deps.commands.myReports(ask)
    } catch {
      // Those already read stay.
    }
    if (this.#open && this.#view === 'mine') await this.#looked()
  }

  /** The player looks at them: what is new of them stays marked until the window closes. */
  async #looked(): Promise<void> {
    if (this.news > 0) await this.#deps.commands.myReportsSeen().catch(() => {})
  }

  turnTo(view: 'new' | 'mine'): void {
    this.#view = view
    if (view === 'mine') void this.#looked()
  }

  /** Opens the window on `crash`, or on a report made by hand, and makes the report. Never rejects. */
  async show(crash: Failed | null): Promise<void> {
    if (this.#sending) return
    // Somebody who comes back to a report that has news came for it.
    this.turnTo(crash === null && this.news > 0 ? 'mine' : 'new')
    if (crash === null && this.#mine.length > 0) void this.follow(true)
    const turn = ++this.#turn
    this.#open = true
    this.#about = crash
    this.#report = null
    this.#error = this.#outcome = this.#number = this.#saved = null
    try {
      // Settings that cannot be written are not this window's matter.
      await this.#deps.flush().catch(() => {})
      const report = await this.#deps.commands.prepareReport(
        this.#deps.config(),
        this.#deps.diagnostic(),
        crash !== null,
      )
      if (turn === this.#turn) this.#report = report
    } catch (error) {
      if (turn === this.#turn) this.#error = messageOf(error)
    }
  }

  /** The press of Send. Never rejects: the outcome says how it went. */
  async send(): Promise<void> {
    if (this.#sending || !this.#report || this.#outcome === 'sent') return
    this.#sending = true
    this.#outcome = null
    this.#saved = null
    try {
      const sent = await this.#deps.commands.sendReport(this.said)
      this.#outcome = sent.kind
      if (sent.kind === 'sent') {
        this.#number = sent.number
        this.#sentFor = this.#about
        this.said = ''
        void this.follow(false)
      }
    } catch {
      this.#outcome = 'error'
    } finally {
      this.#sending = false
    }
  }

  /** The player's words to the team's answer to `report`. How it went; `error` is one the backend could not even try. */
  async writeBack(report: MyReport, said: string): Promise<WrittenBack['kind'] | 'error'> {
    try {
      const { kind } = await this.#deps.commands.writeBack(report.number, report.answer, said)
      // (Late: what the team said since is what the player wants to read.)
      if (kind === 'sent') this.#wrote(report.number, said.trim())
      else if (kind === 'late') await this.follow(true)
      return kind
    } catch {
      return 'error'
    }
  }

  #wrote(number: number, back: string): void {
    this.#mine = this.#mine.map((one) => (one.number === number ? { ...one, back, state: 'looking' } : one))
  }

  /** Keeps it as a file, for a player whose report did not leave. */
  async save(): Promise<void> {
    try {
      this.#saved = await this.#deps.commands.saveReport(this.said)
    } catch (error) {
      this.#error = messageOf(error)
    }
  }

  /** Closes the window, which stays while the report is on its way. */
  close(): void {
    if (this.#sending) return
    this.#open = false
    this.#turn += 1
    if (this.#view === 'mine') this.#mine = this.#mine.map((report) => ({ ...report, news: false }))
  }
}
