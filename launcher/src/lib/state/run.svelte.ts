import type { Commands } from '../backend/commands'
import type { Events, Unlisten } from '../backend/events'
import type { Config, Hungry, ProcessKind, StartCheck } from '../backend/types'
import { t, type MessageId } from '../i18n/index.svelte'
import { nativeSaid } from './nativeSaid'
import type { Notify, StoreNotice } from './notify'
import { parseShadersEnd, type ShadersEnd } from './progress'
import { reduceRun, type RunEvent, type RunState } from './run'
import { acceptedForGood, acceptForGood, goneNotice, startQuestions, unmadeWhy, type StartQuestion } from './startCheck'
import { messageOf, onLinux } from '../util'

export interface RunDeps {
  commands: Pick<Commands, 'startProcess' | 'stopProcess'>
  events: Pick<Events, 'onProcessStatus' | 'onProcessLog'>
  config: () => Config
  diagnostic: () => boolean
  /**
   * PLAY and Compile only wait (play() and prepare() do nothing): a recommend answer may be writing the settings file
   * the game reads (#3723).
   */
  runBlocked: () => boolean
  /** Runtime packages are installing: no start (PLAY or Compile), as the backend would refuse it; a notice says why. */
  runtimesBusy: () => boolean
  /** The launcher is installing its own update, and restarts by itself after: no start either. */
  updating?: () => boolean
  notify: Notify
  /** Awaited before every start (the settings are saved first). */
  beforeStart: () => Promise<void>
  /** What to ask the player before a start; a check that fails holds no start back. */
  startCheck?: () => Promise<StartCheck>
  /** A Mac without Apple's D3DMetal: the player gets it, and `play` goes on. */
  askMetal?: (play: () => void) => void
  /** A Mac short of memory: the player picks what quits for the game, and `play` goes on. */
  askApps?: (hungry: Hungry, play: () => void) => void
  /** On a Mac with little memory: what to change first. False: there is nothing to ask. */
  askSmallMac?: (play: () => void) => boolean
  /** The player picks the game's folder: true once another one is taken. */
  chooseGame?: () => Promise<boolean>
  /** Goes to PC SETUP, for a question whose remedy is there. */
  openSetup?: () => void
  /** Turns frame generation off for the next game. */
  turnGenerationOff?: () => void
  /** Goes to SETTINGS where frame generation is. */
  openGeneration?: () => void
  /** The next game is played with the usual engine again. */
  useUsualEngine?: () => void
  /** Whether this card uses the runtime package with this id. */
  usesPackage?: (id: string) => boolean
  /** Takes the notice with this key away. */
  withdraw?: (key: string) => void
  /** Called once each time a run that was active ends in ready or failed. */
  onEnded: () => void
  /** Called once each time a run reaches playing (the game is up). */
  onPlaying?: () => void
}

const QUESTION = 'run.start_question'
/** Among what the player said yes to: who holds the memory. Asked once while the launcher is open. */
const APPS = 'apps'

const ACTIVE: ReadonlySet<RunState['kind']> = new Set(['starting', 'preparing', 'playing', 'stopping'])

/** PLAY's preparation did not end well, for the reason `why`: the game starts all the same, and stutters. */
function unmadeNotice(why: string): StoreNotice {
  const body = `${unmadeWhy(why)} ${t('run.unmade.body')}`
  return { tone: 'warn', title: t('run.unmade.title'), body, key: 'run.unmade' }
}

/**
 * The notice of a shader preparation that ended with the pipeline list unmade, with the reason the game gave: one at a
 * time (a newer one replaces it).
 */
function shadersEndNotice(end: ShadersEnd, why?: string | null): StoreNotice {
  const key = 'run.shaders_end'
  switch (end) {
    case 'failed':
      return {
        tone: 'warn',
        title: t('setup.shaders.end.failed'),
        body: why ? `${unmadeWhy(why)} ${t('setup.shaders.end.failed_body')}` : t('setup.shaders.end.failed_body'),
        key,
      }
    // It ran and failed, as above, but the next start does not try it again: the words of one that is given up say what makes it.
    case 'last_try':
      return {
        tone: 'warn',
        title: t('setup.shaders.end.failed'),
        body: why ? `${unmadeWhy(why)} ${t('setup.shaders.end.gave_up_body')}` : t('setup.shaders.end.gave_up_body'),
        key,
      }
    // It is not tried again right away, but later: with more memory free or the next pipeline the game meets, or in a week.
    case 'rests':
      return {
        tone: 'warn',
        title: t('setup.shaders.end.failed'),
        body: why ? `${unmadeWhy(why)} ${t('setup.shaders.end.rests_body')}` : t('setup.shaders.end.rests_body'),
        key,
      }
    case 'stopped':
      return { tone: 'info', title: t('setup.shaders.end.stopped'), body: t('setup.shaders.end.stopped_body'), key }
    case 'gave_up':
      return { tone: 'warn', title: t('setup.shaders.end.gave_up'), body: t('setup.shaders.end.gave_up_body'), key }
    case 'not_started':
      return {
        tone: 'warn',
        title: t('setup.shaders.end.not_started'),
        body: why ? unmadeWhy(why) : t('setup.shaders.end.not_started_body'),
        key,
      }
  }
}

/** The PLAY run: `reduceRun` fed by the backend's events and the user's actions. */
export class RunStore {
  #state = $state<RunState>({ kind: 'ready' })
  /** The kind of the active process, from the last status that is not a profile one: null once it is inactive. */
  #kind: ProcessKind | null = null
  /** Why the last stop() was refused (the backend's message); null otherwise. */
  #error = $state<string | null>(null)
  /** The run on screen (or the failed one) got as far as playing. */
  #reachedPlaying = $state(false)
  /** True from the moment play() or prepare() is accepted until startProcess answers (beforeStart is awaited). */
  #requesting = $state(false)
  /** The settings are being saved before a start: nothing runs yet, so a stop only calls the start off. */
  #saving = $state(false)
  /** What the player said to start with anyway (`StartQuestion.about`). */
  readonly #accepted: string[] = []
  /** This run's reason for its shaders not prepared was told. */
  #unmadeTold = false
  /** Why this run is not the native engine's was told. */
  #unusedTold = false
  /** Counts stop() requests: a refusal speaks only for the latest one (an older run's late refusal is ignored). */
  #stopRequest = 0
  readonly #deps: RunDeps

  constructor(deps: RunDeps) {
    this.#deps = deps
  }

  get state(): RunState {
    return this.#state
  }

  /** A run is under way: from the moment a start is accepted (the settings still being saved) until it ends. */
  get active(): boolean {
    return this.#requesting || ACTIVE.has(this.#state.kind)
  }

  /** The settings are being saved before a start: nothing was sent to the backend yet (PLAY says Starting). */
  get saving(): boolean {
    return this.#saving
  }

  /** Why the last stop() was refused; cleared by the next stop, play or prepare, or by any change of the run's kind. */
  get error(): string | null {
    return this.#error
  }

  /**
   * Whether the current run got as far as playing: a failure says how long the game ran (`playedSecs`) but a crash during
   * the compile or the start has a time too, so only this tells a game that ran from one that never did. Set when the
   * state becomes playing, kept by the failure, reset by any move out of ready or failed (the next run).
   */
  get reachedPlaying(): boolean {
    return this.#reachedPlaying
  }

  /** Forgets the refusal of a stop or start (the player dismissed it). */
  clearError(): void {
    this.#error = null
  }

  /** The state's kind read afresh (what a flow that awaits must do: events move the state meanwhile). */
  #kindNow(): RunState['kind'] {
    return this.#state.kind
  }

  #dispatch(event: RunEvent): void {
    const before = this.#state
    const after = reduceRun(before, event)
    if (after === before) return
    this.#state = after
    // A refused stop's message stays while the run keeps its kind (a preparation's progress does not hide it).
    if (after.kind !== before.kind) this.#error = null
    // Any move out of ready or failed is a new run (one whose start was missed can fail straight from ready).
    if (after.kind === 'playing') {
      this.#reachedPlaying = true
      if (before.kind !== 'playing') this.#deps.onPlaying?.()
    } else if (before.kind === 'ready' || before.kind === 'failed') this.#reachedPlaying = false
    if (ACTIVE.has(before.kind) && (after.kind === 'ready' || after.kind === 'failed')) {
      this.#kind = null
      this.#deps.onEnded()
    }
  }

  async connect(): Promise<Unlisten> {
    const offStatus = await this.#deps.events.onProcessStatus((status) => {
      if (status.kind !== 'profile') this.#kind = status.active ? status.kind : null
      this.#dispatch({ type: 'status', status })
      // A shader preparation that left the pipeline list unmade ends well all the same (its process exits 0): PC SETUP
      // goes back to "Not compiled yet", and the notice says why.
      const end = status.kind === 'shaders' && !status.active ? parseShadersEnd(status.message) : null
      if (end) this.#deps.notify(shadersEndNotice(end, status.unmadeWhy))
      if (status.kind === 'play' && status.unmadeWhy && !this.#unmadeTold) {
        this.#deps.notify(unmadeNotice(status.unmadeWhy))
      }
      if (status.kind === 'play' && status.nativeUnused && !this.#unusedTold) this.#tellUnused(status.nativeUnused)
      this.#unusedTold = status.active && (this.#unusedTold || !!status.nativeUnused)
      if (status.kind === 'play' && !status.active && status.generatedNone) this.#tellNoneGenerated()
      this.#unmadeTold = status.active && (this.#unmadeTold || !!status.unmadeWhy)
    })
    let offLog: Unlisten
    try {
      offLog = await this.#deps.events.onProcessLog((lines) => {
        // Only a PLAY run's output can show the game running; a shader preparation's cannot, whatever its lines say.
        if (this.#kind !== 'play') return
        this.#dispatch({ type: 'log', lines })
      })
    } catch (error) {
      offStatus()
      throw error
    }
    return () => {
      offStatus()
      offLog()
    }
  }

  /** The native engine was chosen, and this game is played with the usual one: why, and a way not to try again. */
  #tellUnused(why: string): void {
    const { useUsualEngine } = this.#deps
    const key = 'run.native_unused'
    const onclick = (): void => {
      this.#deps.withdraw?.(key)
      useUsualEngine?.()
    }
    this.#deps.notify({
      tone: 'warn',
      title: t('native.unused.title'),
      body: nativeSaid(why),
      key,
      ...(useUsualEngine && { actions: [{ label: t('native.off'), onclick }] }),
    })
  }

  /** Frame generation was on through the game that ended and made no picture: it cost frames for nothing. */
  #tellNoneGenerated(): void {
    const { turnGenerationOff, openGeneration } = this.#deps
    const key = 'run.none_generated'
    const button = (label: MessageId, act?: () => void) => {
      const onclick = (): void => {
        this.#deps.withdraw?.(key)
        act?.()
      }
      return act ? [{ label: t(label), onclick }] : []
    }
    this.#deps.notify({
      tone: 'warn',
      title: t('run.none_generated.title'),
      body: t('run.none_generated.body'),
      key,
      actions: [
        ...button('run.none_generated.off', turnGenerationOff),
        ...button('play.notice.open_paths', openGeneration),
      ],
    })
  }

  async #check(): Promise<StartCheck | null> {
    try {
      return (await this.#deps.startCheck?.()) ?? null
    } catch {
      return null
    }
  }

  /** Says which files of the packages this card uses are not there, once a start. */
  #tellGone(check: StartCheck): void {
    const { usesPackage = () => true } = this.#deps
    const files = check.gone.filter((gone) => usesPackage(gone.package)).map((gone) => gone.file)
    if (files.length === 0) return
    const folder = this.#deps.config().paths.leonidaExe.replace(/[\\/][^\\/]+$/, '')
    this.#deps.notify(goneNotice(files, folder))
  }

  /** Asks it in a notice: its last button starts all the same, or from the folder picked where there was no game. */
  #ask(question: StartQuestion, kind: 'play' | 'shaders'): void {
    const go = (): void => {
      this.#accepted.push(question.about)
      if (question.forGood) acceptForGood(question.about)
      void (kind === 'play' ? this.play() : this.prepare())
    }
    const toSetup = (): void => {
      this.#deps.withdraw?.(QUESTION)
      this.#deps.openSetup?.()
    }
    if (question.stop) {
      const choose = async (): Promise<void> => {
        if (await this.#deps.chooseGame?.()) await (kind === 'play' ? this.play() : this.prepare())
      }
      this.#deps.notify({
        tone: 'error',
        title: question.title,
        body: question.body,
        key: QUESTION,
        actions: [{ label: t('firstrun.folder.choose'), onclick: () => void choose() }],
      })
      return
    }
    const remedy = question.setup ? [{ label: t('start.open_setup', { page: t('nav.setup') }), onclick: toSetup }] : []
    this.#deps.notify({
      tone: 'warn',
      title: question.title,
      body: question.body,
      key: QUESTION,
      actions: [...remedy, { label: t('start.anyway'), onclick: go }],
    })
  }

  async #start(kind: 'play' | 'shaders'): Promise<void> {
    if (this.#requesting || (this.#state.kind !== 'ready' && this.#state.kind !== 'failed')) return
    if (this.#deps.runtimesBusy()) {
      this.#deps.notify({ tone: 'warn', title: t('play.notice.runtimes_busy'), key: 'run.runtimes_busy' })
      return
    }
    if (this.#deps.updating?.()) {
      const title = t(onLinux() ? 'play.notice.updating_on' : 'play.notice.updating')
      this.#deps.notify({ tone: 'warn', title, key: 'run.updating' })
      return
    }
    this.#deps.withdraw?.(QUESTION)
    this.#requesting = true
    this.#saving = true
    this.#error = null
    // PLAY says Starting at once: the settings save before the start can take a while (a slow or busy disk).
    this.#dispatch({ type: 'start-requested' })
    const stops = this.#stopRequest
    let check: StartCheck | null = null
    try {
      try {
        await this.#deps.beforeStart()
        if (this.#deps.startCheck) check = await this.#check()
      } catch (error) {
        const message = messageOf(error)
        const stopped = this.#kindNow() === 'stopping'
        this.#dispatch({ type: 'start-failed', message, kind })
        // Stopped during the save: the run goes to ready, and why the start could not go on shows through `error`.
        if (stopped && this.#kindNow() === 'ready') this.#error = message
        return
      } finally {
        this.#saving = false
      }
      // Stopped during the save (a second press on PLAY, which then says Starting): the start is not sent.
      if (this.#stopRequest !== stops) {
        this.#dispatch({ type: 'start-cancelled' })
        return
      }
      if (check) {
        if (check.metal && !check.notTheGame && this.#deps.askMetal) {
          this.#dispatch({ type: 'start-held' })
          this.#deps.askMetal(() => void (kind === 'play' ? this.play() : this.prepare()))
          return
        }
        const native = this.#deps.config().launch.engine === 'native'
        // The first question the player did not answer yet.
        const question = startQuestions(check, kind, this.#deps.config().paths.gameDir, native).find(
          ({ about, forGood }) => !this.#accepted.includes(about) && !(forGood && acceptedForGood(about)),
        )
        if (question) {
          this.#dispatch({ type: 'start-held' })
          this.#ask(question, kind)
          return
        }
        // (Before the shaders are compiled, too: a game without ray tracing has others.)
        if (this.#deps.askSmallMac?.(() => void (kind === 'play' ? this.play() : this.prepare()))) {
          this.#dispatch({ type: 'start-held' })
          return
        }
        if (kind === 'play' && check.hungry && this.#deps.askApps && !this.#accepted.includes(APPS)) {
          this.#dispatch({ type: 'start-held' })
          this.#deps.askApps(check.hungry, () => {
            this.#accepted.push(APPS)
            void this.play()
          })
          return
        }
        if (kind === 'play') this.#tellGone(check)
      }
      // An end status that came during the save (nothing of this run was running) does not stand for the run starting now.
      this.#dispatch({ type: 'start-requested' })
      try {
        await this.#deps.commands.startProcess(this.#deps.config(), kind, kind === 'play' && this.#deps.diagnostic())
      } catch (error) {
        const message = messageOf(error)
        const stopped = this.#kindNow() === 'stopping'
        this.#dispatch({ type: 'start-failed', message, kind })
        // The user had asked to stop, so the run goes to ready, not failed: the refusal is shown through `error`.
        if (stopped && this.#kindNow() === 'ready') this.#error = message
      }
    } finally {
      this.#requesting = false
    }
  }

  /** Only from ready or failed, not while a start is blocked or runtimes install: saves the settings first, then starts the game. */
  play(): Promise<void> {
    if (this.#deps.runBlocked()) return Promise.resolve()
    return this.#start('play')
  }

  /**
   * Only from ready or failed, not while a start is blocked or runtimes install: the shader and pipeline preparation
   * without the game (#3719).
   */
  prepare(): Promise<void> {
    if (this.#deps.runBlocked()) return Promise.resolve()
    return this.#start('shaders')
  }

  /**
   * From starting, preparing or playing: asks the backend to stop; `active: false` then ends the run. A refusal restores
   * the state and sets `error`. While the settings are still being saved nothing runs: the start is called off instead.
   */
  async stop(): Promise<void> {
    const kind = this.#state.kind
    if (kind !== 'starting' && kind !== 'preparing' && kind !== 'playing') return
    const before = this.#state
    const request = ++this.#stopRequest
    this.#error = null
    this.#dispatch({ type: 'stop-requested' })
    // Nothing runs while the settings are saved: #start sees the stop and does not start.
    if (this.#saving) return
    try {
      await this.#deps.commands.stopProcess()
    } catch (error) {
      // The backend refused: the run goes on, so the state it had is back. Only while this request's own stopping state
      // is on screen: a status that ended the run, or a later run (stopped again or not), is not undone or blamed.
      if (request !== this.#stopRequest || this.#kindNow() !== 'stopping') return
      this.#dispatch({ type: 'stop-refused', restore: before })
      this.#error = messageOf(error)
    }
  }

  dismiss(): void {
    this.#dispatch({ type: 'dismiss' })
  }
}
