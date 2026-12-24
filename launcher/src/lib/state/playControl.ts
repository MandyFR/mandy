import { tBackend, t } from '../i18n/index.svelte'
import type { PlayScreen } from './playScreen'
import { compileFraction, shownRun } from './playView'
import type { RunState } from './run'
import type { Stores } from './stores'

/** What the PLAY button does and shows now, on the PLAY page and on the bar of the others. */
export interface PlayControl {
  readonly screen: PlayScreen
  /** The run as the screens show it (`shownRun`). */
  readonly run: RunState
  /** 0..1 while compiling, null when not or not known. */
  readonly progress: number | null
  /** What a runtime install in progress says; null when none runs. */
  readonly installing: string | null
  /** "Compile only" waits. */
  readonly compileWaits: boolean
  readonly disabled: boolean
  play(): void
  stop(): void
}

/** The one state of the PLAY button: every getter reads the stores, so a component that uses it follows them. */
export function playControl(stores: Stores): PlayControl {
  const { run, prepare, runtimes, recommend, profileActive } = stores
  return {
    get screen() {
      return stores.screen
    },
    get run() {
      return shownRun(run.state, prepare.state)
    },
    get progress() {
      return compileFraction(this.run)
    },
    /** Runtime packages are installing (at start, or by hand): PLAY waits, as the backend would refuse the start. */
    get installing() {
      return runtimes.busy ? tBackend(runtimes.progress?.message ?? '') || t('runtimes.progress.preparing') : null
    },
    /** "Compile only" waits for what PLAY waits for: packages, an NVIDIA profile run, or a recommend answer being written. */
    get compileWaits() {
      return runtimes.busy || profileActive.current || recommend.busy
    },
    /** PLAY waits for the same; Stop never does (no run is active while packages install). */
    get disabled() {
      const idle = run.state.kind === 'ready' || run.state.kind === 'failed'
      return runtimes.busy || ((recommend.busy || profileActive.current) && idle)
    },
    play: () => void run.play(),
    stop: () => void run.stop(),
  }
}
