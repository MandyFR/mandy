import type { Backend, Commands, Dialogs } from '../backend'
import type { Bootstrap, Hardware, LauncherStats } from '../backend/types'
import type { WindowControls } from '../backend/window'
import { ConsoleStore } from './console.svelte'
import { FgToolsStore } from './fgtools.svelte'
import { MessageStore } from './message.svelte'
import { GameFilesStore } from './gamefiles.svelte'
import { Flag, Loaded } from './loaded.svelte'
import { ModsStore } from './mods.svelte'
import { Motion, createMotionEnv, type MotionEnv } from './motion.svelte'
import { NoticeStore } from './notices.svelte'
import type { Notify } from './notify'
import { playScreen, type PlayScreen } from './playScreen'
import { shownRun } from './playView'
import { PlayWindow } from './playWindow.svelte'
import { PrepareStore } from './prepare.svelte'
import { RecommendStore } from './recommend.svelte'
import { ReportStore } from './report.svelte'
import { RunStore } from './run.svelte'
import { RuntimesStore } from './runtimes.svelte'
import { SavesStore } from './saves.svelte'
import { SelfInstallStore } from './selfInstall.svelte'
import { SessionClock } from './session.svelte'
import { SettingsStore } from './settings.svelte'
import { SetupStore } from './setup.svelte'
import { UiScale } from './uiscale.svelte'
import { UpdateStore } from './update.svelte'

export interface Stores {
  run: RunStore
  settings: SettingsStore
  setup: SetupStore
  gamefiles: GameFilesStore
  runtimes: RuntimesStore
  /** The Mods page: the catalogue and the mods folder. */
  mods: ModsStore
  saves: SavesStore
  /** The first start's install in Mandy's own folder (the box before anything else). */
  selfInstall: SelfInstallStore
  prepare: PrepareStore
  update: UpdateStore
  /** The team's message to every player. */
  message: MessageStore
  /** A bug report the player sends to the team. */
  report: ReportStore
  /** This launcher can count its games by version: the switch is shown (`Bootstrap.liveCount`). */
  liveCount: boolean
  fgTools: FgToolsStore
  recommend: RecommendStore
  console: ConsoleStore
  motion: Motion
  notices: NoticeStore
  stats: Loaded<LauncherStats>
  hardware: Loaded<Hardware>
  /** The backend's commands, for the pages' one-off actions (clear the shader cache, the NVIDIA profile run). */
  commands: Commands
  /** The file and folder pickers. */
  dialogs: Dialogs
  /** The interface size the player chose (`auto` fits the window). */
  uiScale: UiScale
  /** Minimise the launcher while the game runs (the player's choice, off by default). */
  playWindow: PlayWindow
  /** Seconds since the game started playing; null when it is not playing or the window is not seen. */
  session: SessionClock
  /** A profile run (the NVIDIA profile) is active: the run store does not follow those, the update and runtimes wait for them. */
  profileActive: Flag
  /** The window's own buttons. */
  window: WindowControls
  /** The launcher's version, as the backend gave it at start. */
  version: string
  /** The PLAY screen: what the run, the setup, the pipelines and the update say together. */
  readonly screen: PlayScreen
  /** Stops the clocks, the notices' time outs and the motion budget's listeners. */
  dispose(): void
}

export interface StoresOptions {
  /** The page, media query and window behind the motion budget; tests give their own. */
  motionEnv?: MotionEnv
}

const ACTIVE_RUNS: ReadonlySet<string> = new Set(['starting', 'preparing', 'playing', 'stopping'])

/** Builds every store over the backend and wires them to each other; nothing is read or listened to yet (`wiring.svelte.ts`). */
export function createStores(backend: Backend, boot: Bootstrap, options: StoresOptions = {}): Stores {
  const { commands, events, dialogs } = backend

  const notices = new NoticeStore()
  const notify: Notify = (notice) => void notices.push(notice)
  const hardware = new Loaded(() => commands.hardwareInfo())
  const stats = new Loaded(() => commands.launcherStats())
  const profileActive = new Flag()

  const settings: SettingsStore = new SettingsStore({ commands }, boot)
  const config = () => settings.config

  const prepare = new PrepareStore({ commands, config })
  const setup: SetupStore = new SetupStore({
    commands,
    settings,
    hardware: () => hardware.current,
    notify,
    // Only a saved path the backend refused locks PLAY; a refused edit shows on its SETTINGS row only.
    pathErrors: () => settings.savedPathErrors,
  })
  // An answer waits for any process (as beta's isBusyProcess) and for a start whose settings are still being saved.
  const recommend: RecommendStore = new RecommendStore({
    commands,
    config,
    settings,
    runActive: () => run.active || profileActive.current,
  })
  const playWindow = new PlayWindow(backend.window)
  const run: RunStore = new RunStore({
    commands,
    events,
    config,
    diagnostic: () => setup.diagnostic,
    // A recommend answer may be writing settings.ini: the game must not read it half written.
    runBlocked: () => recommend.busy,
    runtimesBusy: () => runtimes.busy,
    notify,
    beforeStart: () => settings.flush(),
    onPlaying: () => playWindow.playing(),
    onEnded: () => {
      playWindow.ended()
      void prepare.refresh()
      void stats.refresh()
      void setup.refresh()
      // The game's own menu can change settings.ini while it runs.
      void settings.loadValues()
      // The packages that could not install themselves while the run was on.
      void runtimes.autoInstall(hardware.current)
      // The recommend card is not read again here: a read starts leonida.exe; beta only redraws the card at a run's
      // end (it follows the run reactively) and reads it again after a failed answer.
    },
  })
  const processActive = () => profileActive.current || ACTIVE_RUNS.has(run.state.kind)
  const runtimes: RuntimesStore = new RuntimesStore({ commands, events, dialogs, config, processActive, notify })
  const mods = new ModsStore({
    commands,
    events,
    config,
    processActive,
    runtimesBusy: () => runtimes.busy,
    notify,
  })
  const message = new MessageStore({ commands, settings, processActive })
  const update = new UpdateStore({ commands, events, config, processActive, runtimeBusy: () => runtimes.busy, notify })

  const motion = new Motion(
    options.motionEnv ?? createMotionEnv(backend.window, () => commands.windowIsForeground()),
    () => run.state.kind === 'starting' || run.state.kind === 'playing',
  )
  // The clock ticks only while someone can see the window change: the window state the motion budget keeps.
  const session = new SessionClock(
    () => run.state.kind === 'playing',
    () => motion.seen,
  )

  return {
    run,
    settings,
    setup,
    gamefiles: new GameFilesStore({ commands, events, config }),
    runtimes,
    mods,
    saves: new SavesStore({
      commands,
      dataDir: () => settings.config.paths.dataDir,
      gameDir: () => settings.config.paths.gameDir,
    }),
    selfInstall: new SelfInstallStore(
      {
        commands,
        dialogs,
        events,
        notify,
        // After "Later", the launcher goes on where it is: the update check, the team's message and the runtime
        // packages the start put off while the box was up (wiring.svelte.ts `bootStores`).
        resume: () => {
          void update.check().catch(() => {})
          void message.start()
          void runtimes
            .refresh()
            .then(() => runtimes.autoInstall(hardware.current))
            .catch(() => {})
        },
      },
      boot.selfInstall,
    ),
    prepare,
    update,
    message,
    report: new ReportStore({ commands, config, diagnostic: () => setup.diagnostic, flush: () => settings.flush() }),
    liveCount: boot.liveCount === true,
    fgTools: new FgToolsStore({ commands, config }),
    recommend,
    console: new ConsoleStore(),
    motion,
    notices,
    stats,
    hardware,
    commands,
    dialogs,
    uiScale: new UiScale(),
    playWindow,
    session,
    profileActive,
    window: backend.window,
    version: boot.appVersion,
    get screen() {
      return playScreen({
        setupDone: !setup.needsSetup,
        run: shownRun(run.state, prepare.state),
        prepare: prepare.state,
        update: update.state.kind,
        saving: run.saving,
      })
    },
    dispose() {
      motion.destroy()
      session.destroy()
      message.destroy()
      notices.destroy()
    },
  }
}
