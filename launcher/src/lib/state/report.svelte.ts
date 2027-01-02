import type { Commands } from '../backend/commands'
import type { BugReport, Config, MyReport, SentReport, WrittenBack } from '../backend/types'
import { messageOf } from '../util'
import { toGoOnWith } from './report'
import type { RunState } from './run'

export interface ReportDeps {
  commands: Pick<
    Commands,
    | 'prepareReport'
    | 'sendReport'
    | 'saveReport'
    | 'myReports'
    | 'myReportsSeen'
    | 'reportsBlocked'
    | 'writeBack'
  >
  config: () => Config
  diagnostic: () => boolean
  /** Settings still being written: the report says the ones the player has. */
  flush: () => Promise<void>
}

type Failed = Extract<RunState, { kind: 'failed' }>

/** How the last press of Send went; `error` is one the backend could not even try. */
export type Outcome = SentReport['kind'] | WrittenBack['kind'] | 'error'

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
  #blocked = $state<string | null>(null)
  said = $state('')
  /** What goes into a report sent already takes the log of the last game along. */
  withLog = $state(true)
  /** The number of the report this one goes on with; null for a new one, undefined until the player said which. */
  #goesOn = $state<number | null | undefined>(undefined)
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

  /** Those this one may belong to, while the player has not said. */
  get offered(): MyReport[] {
    if (this.#goesOn !== undefined || this.#outcome !== null) return []
    return toGoOnWith(this.#mine, this.#report?.bug ?? '', this.#report?.v ?? '', Date.now() / 1000)
  }

  /** The report sent already that this one goes into. */
  get goesOn(): MyReport | null {
    return this.#mine.find((one) => one.number === this.#goesOn) ?? null
  }

  /** The player says which report this one goes on with: null for none, undefined to be asked again. */
  goOnWith(one: MyReport | null | undefined): void {
    this.#goesOn = one ? one.number : one
    this.#outcome = null
    this.#view = 'new'
  }

  /** The team takes no more from this player: its words, empty for none of its own; null where they may send. */
  get blocked(): string | null {
    return this.#blocked
  }

  /** One of them has words of the team the player has not read. */
  get answered(): boolean {
    return this.#mine.some((report) => report.news && report.answer !== '')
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
    this.#blocked = await this.#deps.commands.reportsBlocked().catch(() => null)
    if (turn !== this.#turn) return
    this.#open = true
    this.#about = crash
    this.#report = null
    this.#error = this.#outcome = this.#number = this.#saved = null
    this.#goesOn = undefined
    this.withLog = true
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
    if (this.#sending || this.#outcome === 'sent') return
    const one = this.goesOn
    if (one) return this.#add(one)
    if (!this.#report) return
    this.#sending = true
    this.#outcome = null
    this.#saved = null
    try {
      const sent = await this.#deps.commands.sendReport(this.said)
      this.#outcome = sent.kind
      if (sent.kind === 'banned') this.#blocked = sent.said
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

  /** What the player adds to a report of theirs. */
  async #add(one: MyReport): Promise<void> {
    this.#sending = true
    this.#outcome = null
    this.#saved = null
    const said = this.said
    try {
      const went = await this.#deps.commands.writeBack(one.number, one.answer, said, this.withLog)
      const { kind } = went
      if (went.kind === 'banned') this.#blocked = went.said
      if (kind === 'sent') {
        this.#number = one.number
        this.#sentFor = this.#about
        this.said = ''
        this.#wrote(one.number, said.trim())
      }
      // (What the team said since is what the player wants to read.)
      else if (kind === 'late') await this.follow(true)
      this.#outcome = kind
    } catch {
      this.#outcome = 'error'
    } finally {
      this.#sending = false
    }
  }

  #wrote(number: number, back: string): void {
    const now = (one: MyReport) => (one.state === 'dev' ? one.state : 'looking')
    this.#mine = this.#mine.map((one) => (one.number === number ? { ...one, back, state: now(one) } : one))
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
