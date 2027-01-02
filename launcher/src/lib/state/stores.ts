import { versionName } from '../version'
import type { Backend, Commands, Dialogs } from '../backend'
import type { Bootstrap, GameDisplay, Hardware, LauncherStats } from '../backend/types'
import type { WindowControls } from '../backend/window'
import { t, tBackend } from '../i18n/index.svelte'
import { runtimeNeeded } from '../settings/rules'
import { onLinux } from '../util'
import { ConsoleStore } from './console.svelte'
import type { Navigate } from './context'
import { EngineStore } from './engine.svelte'
import { FgToolsStore } from './fgtools.svelte'
import { MessageStore } from './message.svelte'
import { FirstSteps } from './firstSteps.svelte'
import { GameFilesStore } from './gamefiles.svelte'
import { GivenZipStore } from './givenZip.svelte'
import { Flag, Loaded } from './loaded.svelte'
import { HungryStore } from './hungry.svelte'
import { SmallMacStore } from './smallMac.svelte'
import { MetalStore } from './metal.svelte'
import { ModImportStore } from './modImport.svelte'
import { ModSourcesStore } from './modSources.svelte'
import { ModsStore } from './mods.svelte'
import { Motion, createMotionEnv, type MotionEnv } from './motion.svelte'
import { NoticeStore } from './notices.svelte'
import type { Notify } from './notify'
import { playScreen, type PlayScreen } from './playScreen'
import { shownRun } from './playView'
import { PlayWindow } from './playWindow.svelte'
import { PlayersStore } from './players.svelte'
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
import { TexturesStore } from './textures.svelte'
import { CardTexturesStore } from './cardTextures.svelte'
import { UiScale } from './uiscale.svelte'
import { UpdateStore } from './update.svelte'
import { messageOf } from '../util'

export interface Stores {
  run: RunStore
  settings: SettingsStore
  /** Which engine PLAY starts. */
  engine: EngineStore
  /** The game's textures made ready ahead, for the native one. */
  textures: TexturesStore
  /** Those the card unpacks itself. */
  cardTextures: CardTexturesStore
  setup: SetupStore
  /** The first steps, on PLAY. */
  firstSteps: FirstSteps
  gamefiles: GameFilesStore
  runtimes: RuntimesStore
  /** The Mods page: the catalogue and the mods folder. */
  mods: ModsStore
  /** A mod the player brings from elsewhere. */
  modImport: ModImportStore
  /** A Mac short of memory before PLAY. */
  hungry: HungryStore
  smallMac: SmallMacStore
  /** A Mac without Apple's D3DMetal before PLAY. */
  metal: MetalStore
  modSources: ModSourcesStore
  saves: SavesStore
  /** The first start's install in Mandy's own folder (the box before anything else). */
  selfInstall: SelfInstallStore
  prepare: PrepareStore
  update: UpdateStore
  /** A Mandy zip the player drops on the window or picks. */
  givenZip: GivenZipStore
  /** The team's message to every player. */
  message: MessageStore
  /** A bug report the player sends to the team. */
  report: ReportStore
  /** This launcher can count its games by version: the switch is shown (`Bootstrap.liveCount`). */
  liveCount: boolean
  /** It knows where to look for updates: not so for a launcher built from the public source alone. */
  knowsPlaces: boolean
  /** It can send a bug report; without, the report is saved as a file. */
  sendsReports: boolean
  fgTools: FgToolsStore
  /** DittoSR's file is there; null until it was looked for. */
  ditto: Loaded<boolean>
  /** The connected displays; null until they were looked for. */
  displays: Loaded<GameDisplay[]>
  /** How many people are in game now. */
  players: PlayersStore
  /** Seconds played in the games started from here; null until read, or when they cannot be. */
  playtime: Loaded<number | null>
  /** A game, a shader preparation or a profile run is on. */
  processActive: () => boolean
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
  /** The shell hands over its navigation, for the notices the stores raise. */
  goThrough: (navigate: Navigate) => void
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
  let navigate: Navigate = () => {}

  const settings: SettingsStore = new SettingsStore(
    {
      commands,
      onGameNear: (folder) =>
        notify({
          tone: 'info',
          title: t('game.near.title'),
          body: t('game.near.body', { folder }),
          key: 'run.game_folder',
        }),
    },
    boot,
  )
  const config = () => settings.config

  const prepare = new PrepareStore({ commands, config })
  const engine = new EngineStore({ commands, settings })
  const textures = new TexturesStore({ commands, events, settings })
  const setup: SetupStore = new SetupStore({
    commands,
    events,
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
  /** The player picks the game's folder. A folder without the game's exe is refused, and the one there was stays. */
  async function chooseGame(): Promise<boolean> {
    const title = t('firstrun.folder.title')
    try {
      const picked = await dialogs.pickFolder(config().paths.gameDir || undefined, title)
      if (!picked) return false
      const refused = await settings.setPath('gameDir', picked)
      if (refused !== null) notify({ tone: 'error', title, body: tBackend(refused), key: 'run.game_folder' })
      return refused === null
    } catch (error) {
      notify({ tone: 'error', title, body: messageOf(error), key: 'run.game_folder' })
      return false
    }
  }
  const playWindow = new PlayWindow(backend.window)
  const hungry = new HungryStore(commands)
  const smallMac = new SmallMacStore(() => hardware.current, settings)
  const metal = new MetalStore({
    fetch: async () => {
      await commands.fetchMetal(config())
      await settings.loadValues()
    },
    image: () => commands.metalImage(),
    take: async (image) => {
      await commands.takeMetal(config(), image)
      // (What a first start's picture begins with is written once D3DMetal is there.)
      await settings.loadValues()
    },
    open: () => commands.openLink('d3dmetal'),
    pick: async () => (await dialogs.pickFiles([{ name: t('start.metal.filter'), extensions: ['dmg'] }]))[0] ?? null,
  })
  const run: RunStore = new RunStore({
    commands,
    events,
    config,
    diagnostic: () => setup.diagnostic,
    // A recommend answer may be writing settings.ini: the game must not read it half written.
    runBlocked: () => recommend.busy,
    runtimesBusy: () => runtimes.busy,
    updating: () => update.state.kind === 'installing' || givenZip.state.kind === 'installing',
    notify,
    beforeStart: () => settings.flush(),
    startCheck: () => commands.startCheck(config(), prepare.state),
    askApps: (who, play) => hungry.ask(who, play),
    askSmallMac: (play) => smallMac.ask(play),
    askMetal: (play) => void metal.ask(play),
    withdraw: (key) => notices.withdraw(key),
    openSetup: () => navigate('setup'),
    turnGenerationOff: () => settings.setValue('frame_generation', 'off'),
    openGeneration: () => navigate('settings', 'image'),
    useUsualEngine: () => engine.choose('usual'),
    chooseGame,
    usesPackage: (id) => runtimeNeeded(id, hardware.current),
    onPlaying: () => playWindow.playing(),
    onEnded: () => {
      playWindow.ended()
      void prepare.refresh()
      void stats.refresh()
      void engine.refresh()
      void textures.refresh()
      void cardTextures.refresh()
      void setup.refresh()
      void saves.readCurrent()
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
  const cardTextures = new CardTexturesStore({ commands, settings, runtimes })
  const mods = new ModsStore({
    commands,
    events,
    config,
    processActive,
    runtimesBusy: () => runtimes.busy,
    notify,
  })
  const message = new MessageStore({ commands, settings, processActive })
  /** Linux: an install replaced the game's runtime, and this launcher goes on with it. */
  const installed = async (leonidaExe: string, version: string): Promise<void> => {
    const same = leonidaExe === config().paths.leonidaExe
    // The backend wrote it down for a first install; this window saves its own settings over that.
    const refused = await settings.setPath('leonidaExe', leonidaExe)
    if (refused === null) notify({ tone: 'info', title: t('update.installed', { version: versionName(version) }) })
    else notify({ tone: 'error', title: t('update.failed'), body: refused })
    // An update on offer may be this one, given as a zip; after an older version there is one again. (Not while an update
    // installs: the store does not check then.)
    void update.check()
    // Another path is read anew by itself (wiring.svelte.ts `watchPaths`).
    if (!same) return
    void settings.loadValues().then(() => setup.refresh())
    void runtimes.refresh().then(() => runtimes.autoInstall(hardware.current))
    void prepare.refresh()
  }
  const update = new UpdateStore({
    commands,
    events,
    config,
    processActive,
    runtimeBusy: () => runtimes.busy,
    installed,
    notify,
  })
  const givenZip = new GivenZipStore({
    commands,
    dialogs,
    events,
    config,
    waits: () => {
      if (processActive()) return t('update.error.process_running')
      if (update.state.kind === 'installing') return t(onLinux() ? 'play.notice.updating_on' : 'play.notice.updating')
      return runtimes.busy ? t('update.error.runtime_busy') : null
    },
    installed,
    notify,
  })

  const modImport = new ModImportStore({
    commands,
    dialogs,
    config,
    mods,
    // A zip of Mandy dropped on the Mods page is still an update.
    mandy: (paths) => void givenZip.look(paths),
    notify,
  })

  const modSources = new ModSourcesStore({ commands, events: backend.events, mods, modImport, notify })

  const motion = new Motion(
    options.motionEnv ?? createMotionEnv(backend.window, () => commands.windowIsForeground()),
    () => run.state.kind === 'starting' || run.state.kind === 'playing',
  )
  // The clock ticks only while someone can see the window change: the window state the motion budget keeps.
  const session = new SessionClock(
    () => run.state.kind === 'playing',
    () => motion.seen,
  )

  const saves: SavesStore = new SavesStore({
    commands,
    dataDir: () => settings.config.paths.dataDir,
    gameDir: () => settings.config.paths.gameDir,
    // Changed only once it is written.
    setDataDir: async (folder) => (await settings.setPath('dataDir', folder)) ?? settings.error,
    processActive,
  })
  const firstSteps = new FirstSteps({
    due: () => settings.config.firstSteps === true,
    needsSetup: () => setup.needsSetup,
    markDone: () => settings.markFirstSteps(),
  })

  return {
    run,
    settings,
    engine,
    textures,
    cardTextures,
    setup,
    firstSteps,
    gamefiles: new GameFilesStore({ commands, events, config }),
    runtimes,
    mods,
    modImport,
    hungry,
    smallMac,
    metal,
    modSources,
    saves,
    selfInstall: new SelfInstallStore(
      {
        commands,
        dialogs,
        events,
        notify,
        // After "Later", the launcher goes on where it is: the update check, the team's message and the runtime
        // packages the start put off while the box was up (wiring.svelte.ts `bootStores`).
        resume: () => {
          void settings.findGame().catch(() => {})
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
    givenZip,
    message,
    report: new ReportStore({ commands, config, diagnostic: () => setup.diagnostic, flush: () => settings.flush() }),
    liveCount: boot.liveCount === true,
    knowsPlaces: boot.knowsPlaces !== false,
    sendsReports: boot.sendsReports !== false,
    fgTools: new FgToolsStore({ commands, config }),
    ditto: new Loaded(() => commands.dittoFound(config())),
    displays: new Loaded(() => commands.gameDisplays()),
    players: new PlayersStore({
      commands,
      wanted: () => boot.liveCount === true && settings.config.countPlays !== false,
    }),
    playtime: new Loaded(() => commands.playtimeSeconds()),
    processActive,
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
    goThrough: (shell) => (navigate = shell),
    get screen() {
      return playScreen({
        setupDone: !firstSteps.open,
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
