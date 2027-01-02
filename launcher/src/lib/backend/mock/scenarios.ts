// Invented sample data for the mock backend: no real paths, captures or game log lines.
import type {
  Bootstrap,
  Config,
  CurrentSave,
  FgTools,
  GivenZip,
  Hardware,
  LauncherStats,
  LaunchOptions,
  LogLine,
  Package,
  PrepareState,
  ProcessStatus,
  SavesAnswer,
  SaveSource,
  MyReport,
  NativeEngine,
  SentReport,
  SetupCheck,
  StartCheck,
  TeamMessage,
  UpdateInfo,
  Values,
  VideoMemory,
} from '../types'
import { definitions } from './definitions'

export const SCENARIO_NAMES = [
  'first-run',
  'first-steps',
  'first-steps-nothing',
  'first-steps-refused',
  'saves-elsewhere',
  'update-ready',
  'ready',
  'first-start',
  'new-driver',
  'may-compile',
  'compiling-shaders',
  'compiling-pipelines',
  'starting',
  'playing',
  'stopping',
  'failed',
  'card-hung',
  'card-compiler',
  'card-driver',
  'card-refused',
  'none-generated',
  'files-missing',
  'no-game',
  'sites-silent',
  'zip-unknown',
  'zip-another',
  'disk-low',
  'memory-short',
  'memory-restart',
  'memory-drive',
  'mac-hungry',
  'mac-small',
  'mac-no-metal',
  'dll-gone',
  'one-channel',
  'setup-problems',
  'setup-full',
  'settings-loaded',
  'console-busy',
  'runtime-missing',
  'card-8gb',
  'card-12gb',
  'card-unknown',
  'memory-over',
  'memory-brief',
  'memory-changed',
  'message',
  'news',
  'message-and-news',
  'report-many',
  'report-offline',
  'my-reports',
  'reports-blocked',
  'native-offered',
  'native-left-out',
  'native-gone',
  'native-held',
  'native-first',
  'native-shaders',
  'native-ready',
  'native-unused',
  'native-crashed',
  'native-no-room',
] as const

export type ScenarioName = (typeof SCENARIO_NAMES)[number]

export function isScenarioName(value: string | null): value is ScenarioName {
  return value !== null && (SCENARIO_NAMES as readonly string[]).includes(value)
}

/**
 * One step of a process run: the status and/or the log lines arrive `delayMs` after the previous step (the backend
 * sends the game's lines without a status).
 */
export interface StatusStep {
  delayMs: number
  status?: ProcessStatus
  log?: LogLine[]
}

export interface Scenario {
  bootstrap: Bootstrap
  prepareState: PrepareState
  /** What PLAY asks first. */
  startCheck: StartCheck
  update: UpdateInfo
  /** The backend's error when Mandy's sites do not answer. */
  sitesSilent: string | null
  /** What the zip the player gives is. */
  givenZip: GivenZip
  /** The team's message to show, if any. */
  message: TeamMessage | null
  /** What the relay says to a report. Nothing leaves a mock. */
  sent: SentReport
  /** The reports this player sent. */
  myReports: MyReport[]
  reportsBlocked: string | null
  checks: SetupCheck[]
  hardware: Hardware
  /** The native engine on this PC. */
  nativeEngine: NativeEngine
  stats: LauncherStats
  packages: Package[]
  fgTools: FgTools | null
  settings: Values
  statusScript: StatusStep[]
  /** The run is already under way when the first status listener subscribes (the screens that show a run). */
  startOnLoad: boolean
  /** How long the game takes to stop after STOP, so the Stopping screen can be seen. */
  stopDelayMs: number
  /** Mandy's own save. */
  currentSave: CurrentSave
  /** The saves found on the PC, and how long the search takes; null: the long sample list. */
  foundSaves: SaveSource[] | null
  searchMs: number
  /** What an import is refused for. */
  importRefused: SavesAnswer | null
}

/** Mandy without the native engine's programs. */
const noNative: NativeEngine = { there: false, made: 0, copies: '' }
const withNative: NativeEngine = {
  there: true,
  made: 0,
  copies: 'C:\\Example\\Data\\7952987A\\saves-before-native',
}
const nativeMade: NativeEngine = { ...withNative, made: 4.1 * 1024 ** 3 }

const defaultLaunch: LaunchOptions = {
  engine: 'usual',
  engineChosen: true,
  console: 'series-x',
  resolution: '1920x1080',
  streamBudget: null,
  cardBudget: null,
  dlssPreset: 'default',
  subrenderWorkers: 6,
  dstorageCacheGb: null,
  texturesAhead: 'no',
  cardTextures: 'no',
  cardTexturesDir: '',
  useMfgUnlocker: false,
  mfgUnlocker: '',
  displayMode: 'default',
  gameDisplay: 'last',
  gameDisplayName: '',
  totalFrameRate: 'default',
  advanced: '',
  linuxRunner: 'auto',
  useGamemode: false,
  withoutMods: false,
}

const sampleConfig: Config = {
  paths: {
    gameDir: 'C:\\Example\\Game',
    leonidaExe: 'C:\\Example\\Leonida\\leonida.exe',
    dataDir: 'C:\\Example\\Data',
    cacheDir: 'C:\\Example\\Cache',
    shaderReplace: '',
    winePrefix: '',
    protonPath: '',
  },
  launch: defaultLaunch,
  theme: { preset: 'sunset', colors: {} },
  language: 'en',
  shortcutsAsked: true,
  newsSeen: '2.2.0',
}

/** A first opening: the launcher made this config by itself, and found the game. */
const firstConfig: Config = { ...sampleConfig, shortcutsAsked: false, firstSteps: true }

const noSave: CurrentSave = { slots: 0, newest: 0, title: null, auto: false }

/** What other programs left on a made-up PC. */
function elsewhere(folder: string, save: Partial<SaveSource>): SaveSource {
  return {
    savesDir: `${folder}\\7952987A\\saves`,
    kind: 'folder',
    label: folder.split('\\').at(-2) ?? '',
    slots: 1,
    newest: 1_765_000_000,
    copied: 0,
    bytes: 0,
    title: null,
    auto: false,
    current: false,
    dataDir: null,
    ...save,
  }
}
const otherSaves: SaveSource[] = [
  elsewhere('C:\\Example\\Player\\AppData\\Roaming\\app.sample.game\\data', {
    slots: 6,
    newest: 1_766_600_000,
    title: 'Sample chapter four',
  }),
  elsewhere('D:\\Games\\OtherLauncher\\data', { slots: 2, newest: 1_766_100_000, title: 'Sample chapter two' }),
  elsewhere('C:\\Example\\Player\\AppData\\Local\\Leonida\\d3d12\\data', {
    kind: 'mandy15',
    label: '',
    newest: 1_764_000_000,
    title: 'Sample prologue',
  }),
]

/** A first opening on a PC with all of the game found, and `saves` left by other programs. */
const opening = (saves: SaveSource[], more: Partial<Scenario> = {}): Scenario =>
  scenario({
    bootstrap: bootstrap(firstConfig),
    prepareState: 'not_prepared',
    stats: freshStats,
    currentSave: noSave,
    foundSaves: saves,
    searchMs: 300,
    ...more,
  })

const emptyConfig: Config = {
  ...sampleConfig,
  paths: { gameDir: '', leonidaExe: '', dataDir: '', cacheDir: '', shaderReplace: '', winePrefix: '', protonPath: '' },
}

function bootstrap(config: Config, notice: string | null = null): Bootstrap {
  return {
    appVersion: '2.0.0',
    config,
    configPath: 'C:\\Example\\Config\\launcher.json',
    defaultLaunch,
    definitions,
    notice,
  }
}

const upToDate: UpdateInfo = {
  currentVersion: '2.0.0',
  latestVersion: '2.0.0',
  updateAvailable: false,
  releaseName: 'Sample release 2.0.0',
  releaseUrl: '',
  notes: '',
  assetSize: null,
}

const newerRelease: UpdateInfo = {
  ...upToDate,
  latestVersion: '1.10.0',
  updateAvailable: true,
  releaseName: 'Sample release 1.10.0',
  notes: 'Sample notes: faster start, new themes.',
  assetSize: 12_582_912,
}

const officialZip: GivenZip = {
  path: '',
  version: '2.2.1',
  currentVersion: '2.2.0',
  origin: 'official',
  older: false,
}

const hardware: Hardware = {
  gpu: 'Sample GPU 12 GB',
  vramBytes: 12 * 1024 ** 3,
  logicalCores: 16,
  os: 'Windows 11',
  driver: '999.99',
}

const preparedFor = {
  exeSha256: 'a'.repeat(64),
  gpu: 'Sample GPU 12 GB',
  driver: '999.99',
  cacheDir: 'C:\\Example\\Cache',
  direct3d: '1.620.2.0',
}

const readyStats: LauncherStats = {
  known: 400,
  madeBefore: 400,
  bad: 0,
  ready: 400,
  lastCheckSecs: 3.5,
  lastFullPrecompileSecs: 840,
  lastFullPrecompileAt: 1_765_000_000,
  lastFullPrecompileMade: 400,
  lastStartAt: 1_765_100_000,
  lastStopAt: 1_765_103_600,
  preparedFor,
}

const freshStats: LauncherStats = { preparedFor: null }

const okChecks: SetupCheck[] = [
  { id: 'sample_vram', title: 'Video memory', status: 'ok', detail: 'Enough.', admin: false, reboot: false },
  { id: 'sample_driver', title: 'Display driver', status: 'ok', detail: 'Recent.', admin: false, reboot: false },
]

const problemChecks: SetupCheck[] = [
  {
    id: 'sample_vram',
    title: 'Video memory',
    status: 'warn',
    detail: 'Close to the limit.',
    fix: 'Lower the texture detail.',
    admin: false,
    reboot: false,
    measured: { text: '{used} of {total}', vars: { used: '10 GB', total: '12 GB' } },
    expected: { text: 'under {limit}', vars: { limit: '9 GB' } },
  },
  {
    id: 'sample_pagefile',
    title: 'Page file',
    status: 'bad',
    detail: 'Too small.',
    fix: 'Raise the page file.',
    admin: true,
    reboot: true,
  },
  {
    id: 'sample_driver',
    title: 'Display driver',
    status: 'info',
    detail: 'A newer one exists.',
    admin: false,
    reboot: false,
  },
]

// The checks a PC gets, by their real ids: PC SETUP as a player sees it, with two rows to fix.
const fullChecks: SetupCheck[] = [
  ['gpu', 'ok', '{gpu} · {gb} GB', { gpu: 'NVIDIA GeForce RTX 4070', gb: '12' }],
  ['driver', 'ok', '999.99', {}],
  ['preset', 'ok', 'Series X', {}],
  ['pagefile', 'warn', 'Up to {gb} GB', { gb: '8' }],
  ['nvprofile', 'bad', '{mb} MiB (driver default)', { mb: '512' }],
  ['hags', 'ok', 'On', {}],
  ['gamefiles', 'ok', '{all} files with their sizes', { all: '109' }],
  ['memory', 'ok', '{ram} GB RAM · {free} GB free', { ram: '32', free: '412' }],
].map(([id, status, text, vars]) => ({
  id: id as string,
  title: id as string,
  status: status as SetupCheck['status'],
  detail: 'Sample.',
  ...(status !== 'ok' && { fix: 'Fix' }),
  admin: status !== 'ok',
  reboot: id === 'pagefile',
  measured: { text: text as string, vars: vars as Record<string, string> },
  ...(id === 'pagefile' && { expected: { text: 'System managed or {gb} GB', vars: { gb: '32' } } }),
}))

const packages: Package[] = [
  {
    id: 'sample_a',
    title: 'Sample runtime A',
    detail: 'Sample package.',
    folder: 'C:\\Example\\Leonida\\runtimes\\a',
    status: 'Verified',
    missing: [],
    mismatched: [],
  },
  {
    id: 'sample_b',
    title: 'Sample runtime B',
    detail: 'Sample package.',
    folder: 'C:\\Example\\Leonida\\runtimes\\b',
    status: 'Verified',
    missing: [],
    mismatched: [],
  },
]

// One package missing: the launcher installs it by itself at start (legacy autoInstallRuntimes), so this is the only
// scenario that has one; the others start with their runtimes in place.
const missingPackages: Package[] = packages.map((p) =>
  p.id === 'sample_b' ? { ...p, status: 'Missing', missing: ['sample.dll'] } : p,
)

const settings: Values = { upscaler: 'dlss', upscaler_mode: 'quality' }

const noFgTools: FgTools | null = null

function status(partial: Partial<ProcessStatus> & Pick<ProcessStatus, 'message'>): ProcessStatus {
  return {
    kind: 'play',
    active: true,
    done: null,
    total: null,
    failed: false,
    diagnostic: false,
    reason: null,
    playedSecs: null,
    ...partial,
  }
}

// The statuses speak process.rs's precompile contract, as `progress.ts` reads it: "Starting <kind>", "@note <line>",
// "@shaders <seconds left>" / "@pipelines <seconds left>" with done and total, "" when the preparation is over (the
// game goes on). Plain text is a game line to the reducer, so a script made of it would never leave Launching.
const starting = status({ message: 'Starting Play' })
const firstStartNote = status({ message: '@note First start with this pipeline list (sample).' })
const translating = (done: number) => status({ message: `@shaders ${Math.round((300 - done) / 10)}`, done, total: 300 })
const compiling = (done: number) => status({ message: `@pipelines ${Math.round((400 - done) / 8)}`, done, total: 400 })
const prepared = status({ message: '' })
const madeBefore = status({ message: '@note pipelines: the list was made before (sample).' })

const playScript: StatusStep[] = [
  { delayMs: 0, status: starting },
  { delayMs: 300, status: madeBefore },
]

// Paced so each step can be read in the preview (the mockup launches 1.1 s after the compile).
const firstStartScript: StatusStep[] = [
  { delayMs: 0, status: starting },
  { delayMs: 400, status: firstStartNote },
  { delayMs: 400, status: translating(60) },
  { delayMs: 1200, status: translating(180) },
  { delayMs: 1200, status: translating(300) },
  { delayMs: 600, status: compiling(100) },
  { delayMs: 1200, status: compiling(250) },
  { delayMs: 1200, status: compiling(400) },
  { delayMs: 1100, status: prepared },
]

const failedStatus = status({
  active: false,
  failed: true,
  message: 'The game stopped: the display driver reset (sample message).',
  reason: 'device_lost',
  playedSecs: 95,
  reportable: true,
})

const clearStart: StartCheck = {
  missing: [],
  missingCount: 0,
  archives: 79,
  notTheGame: false,
  room: null,
  memory: null,
  gone: [],
  hungry: null,
  metal: false,
}

const refusedCard: Partial<Scenario> = {
  startOnLoad: true,
  statusScript: [
    { delayMs: 0, status: starting },
    {
      delayMs: 200,
      status: status({
        active: false,
        failed: true,
        message: 'Play ended (sample message).',
        reason: 'unsupported_gpu',
        playedSecs: 1,
        said:
          'the graphics card of this PC cannot run the game: it has no DirectX ray tracing (DXR). Update the graphics ' +
          'driver first: an old one hides what a card can do. The game needs an NVIDIA RTX 20, an AMD RX 6000, an ' +
          'Intel Arc B or a newer card. This PC: Sample GPU 6 GB, driver 999.99.',
      }),
    },
  ],
}

const crashed: Partial<Scenario> = {
  startOnLoad: true,
  statusScript: [
    { delayMs: 0, status: starting },
    { delayMs: 200, status: madeBefore },
    { delayMs: 200, status: failedStatus },
  ],
}

const endedWith = (end: Partial<ProcessStatus>): Partial<Scenario> => ({
  ...crashed,
  statusScript: [
    { delayMs: 0, status: starting },
    { delayMs: 200, status: { ...failedStatus, ...end } },
  ],
})

// Turned off in the BIOS of a PC that has it: the backend's own sentence (pcsetup.rs `check_rebar`).
const rebarOff: SetupCheck = {
  id: 'rebar',
  title: 'Resizable BAR',
  status: 'info',
  detail:
    "Off. It is turned on in the PC's BIOS, often with “Above 4G Decoding”: the game then reaches all of the card's memory at once, which is faster.",
  admin: false,
  reboot: false,
}

// A processor whose correction is in a BIOS update: the backend's own sentence (pcsetup.rs `check_microcode`).
const oldMicrocode: SetupCheck = {
  id: 'microcode',
  title: 'Processor microcode (Intel)',
  status: 'info',
  detail:
    "This processor is one of Intel's 13th and 14th generation that can become unstable until it is corrected, and a game that closes by itself is a usual sign. The correction is in a BIOS update of the motherboard's or PC's maker.",
  fix: null,
  admin: false,
  reboot: false,
  measured: { text: 'Microcode {version}', vars: { version: '0x129' } },
  expected: { text: '{version} or newer', vars: { version: '0x12B' } },
}

const oneChannel: SetupCheck = {
  id: 'memory_channels',
  title: 'Memory channels',
  status: 'warn',
  detail: '2 memory modules on channel A alone (sample).',
  fix: null,
  admin: false,
  reboot: false,
  measured: { text: '{modules} modules on channel {channel} alone', vars: { modules: '2', channel: 'A' } },
  expected: { text: "Two channels (the motherboard's manual says which slots)", vars: {} },
}

const busyScript: StatusStep[] = [
  { delayMs: 0, status: starting },
  { delayMs: 200, status: madeBefore, log: [{ source: 'game', text: 'sample line 1' }] },
  ...Array.from({ length: 5 }, (_, i): StatusStep => ({
    delayMs: 200,
    log: [
      { source: 'game', text: `sample line ${i + 2}` },
      { source: 'shaders', text: `sample shader line ${i + 1}` },
    ],
  })),
]

const hoursAgo = (hours: number): number => Math.floor(Date.now() / 1000) - hours * 3600

function myReport(number: number, about: string, more: Partial<MyReport>): MyReport {
  return {
    number,
    about,
    sentAt: 0,
    crash: false,
    state: 'looking',
    version: '',
    answer: '',
    news: false,
    key: 'sample',
    back: '',
    bug: 'manual',
    ...more,
  }
}

function scenario(overrides: Partial<Scenario>): Scenario {
  return {
    bootstrap: bootstrap(sampleConfig),
    prepareState: 'prepared',
    startCheck: clearStart,
    update: upToDate,
    sitesSilent: null,
    givenZip: officialZip,
    message: null,
    sent: { kind: 'sent', number: 3 },
    myReports: [],
    reportsBlocked: null,
    checks: okChecks,
    hardware,
    nativeEngine: noNative,
    stats: readyStats,
    packages,
    fgTools: noFgTools,
    settings,
    statusScript: playScript,
    startOnLoad: false,
    stopDelayMs: 600,
    currentSave: { slots: 3, newest: 1_765_000_000, title: 'Sample chapter', auto: true },
    foundSaves: null,
    searchMs: 0,
    importRefused: null,
    ...overrides,
  }
}

const laptop8: Hardware = {
  ...hardware,
  gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
  vendor: 0x10de,
  vramBytes: 8188 * 1024 ** 2,
}
const desktop12: Hardware = {
  ...hardware,
  gpu: 'NVIDIA GeForce RTX 4070',
  vendor: 0x10de,
  vramBytes: 12282 * 1024 ** 2,
}
const arc12: Hardware = {
  ...hardware,
  gpu: 'Intel(R) Arc(TM) B580 Graphics',
  vendor: 0x8086,
  vramBytes: 12 * 1024 ** 3,
}
const performance8: Values = { upscaler: 'dlss', upscaler_mode: 'quality' }
const balanced12: Values = { upscaler: 'dlss', upscaler_mode: 'quality' }

/** The last game's memory on `card`, within its budget. */
function measured(card: Hardware, console: string, values: Values): VideoMemory {
  const budgetMb = Math.round(((card.vramBytes ?? 0) / 1024 ** 2) * 0.88)
  return {
    gpu: card.gpu ?? '',
    driver: '999.99',
    usedMb: Math.round(budgetMb * 0.81),
    budgetMb,
    samples: 240,
    over: 0,
    at: 1_765_103_600,
    settings: { console, resolution: '2560x1440', ...values },
  }
}

/** A PC with `card`, at 1440p, its settings and the measure of its last game. */
function onCard(
  card: Hardware,
  launch: Partial<LaunchOptions>,
  values: Values,
  videoMemory: VideoMemory | null,
): Scenario {
  // As the launcher starts them (config.rs `LaunchOptions::default`).
  const fresh: LaunchOptions = { ...defaultLaunch, console: 'series-s', resolution: 'default', subrenderWorkers: 8 }
  const boot = bootstrap({ ...sampleConfig, launch: { ...fresh, resolution: '2560x1440', ...launch } })
  return scenario({
    bootstrap: { ...boot, appVersion: '2.2.0', liveCount: true, defaultLaunch: fresh },
    hardware: card,
    settings: values,
    stats: { ...readyStats, videoMemory, preparedFor: { ...preparedFor, gpu: card.gpu ?? '' } },
  })
}

const message: TeamMessage = {
  id: 'sample-message',
  title: { en: 'Our Discord has moved', fr: 'Le Discord a changé d’adresse', de: 'Unser Discord ist umgezogen' },
  text: {
    en: 'Join the new server for help and news.\nBe careful with links sent to you in private.',
    fr: 'Rejoins le nouveau serveur pour l’aide et les nouveautés.\nMéfie-toi des liens envoyés en privé.',
    de: 'Auf dem neuen Server gibt es Hilfe und Neuigkeiten.\nVorsicht bei Links, die privat geschickt werden.',
  },
  button: {
    label: { en: 'Join the new Discord', fr: 'Rejoindre le nouveau Discord', de: 'Dem neuen Discord beitreten' },
    url: ['https:', '', 'discord.gg', 'GrandTheftPC'].join('/'),
  },
  date: 1_797_897_600,
}

/** A launcher just updated: its last news closed were an older version's. */
const updated: Bootstrap = {
  ...bootstrap({ ...sampleConfig, newsSeen: '2.2.0' }),
  appVersion: '2.2.1',
  liveCount: true,
}

/** A player who chose the native engine. */
const natively = (more: Partial<Scenario> = {}): Scenario =>
  scenario({
    bootstrap: bootstrap({ ...sampleConfig, launch: { ...defaultLaunch, engine: 'native' } }),
    nativeEngine: nativeMade,
    ...more,
  })

export const scenarios: Record<ScenarioName, Scenario> = {
  'first-run': scenario({
    bootstrap: bootstrap(emptyConfig),
    prepareState: 'unknown',
    stats: freshStats,
    checks: problemChecks,
    currentSave: noSave,
    foundSaves: [],
  }),
  'first-steps': opening(otherSaves),
  'first-steps-nothing': opening([]),
  'first-steps-refused': opening(otherSaves, {
    importRefused: { code: 'held', folder: null, listed: false, detail: null },
  }),
  'saves-elsewhere': scenario({ currentSave: noSave, foundSaves: otherSaves }),
  'update-ready': scenario({ update: newerRelease }),
  'sites-silent': scenario({
    sitesSilent: '[unreachable] at git.forge.example/team/mandy, mandy.example;: sample',
  }),
  'zip-unknown': scenario({ givenZip: { ...officialZip, version: '1.9.0', origin: 'unknown', older: true } }),
  'zip-another': scenario({ givenZip: { ...officialZip, origin: 'another' } }),
  ready: scenario({}),
  'first-start': scenario({
    prepareState: 'not_prepared',
    stats: freshStats,
    statusScript: firstStartScript,
  }),
  'new-driver': scenario({
    prepareState: 'new_driver',
    stats: { ...readyStats, preparedFor: { ...preparedFor, driver: '998.00' } },
  }),
  // The launcher cannot tell (a new leonida.exe alone, an older record, an identity part not read).
  'may-compile': scenario({ prepareState: 'unknown' }),
  'compiling-shaders': scenario({
    prepareState: 'not_prepared',
    stats: freshStats,
    startOnLoad: true,
    statusScript: [
      { delayMs: 0, status: starting },
      { delayMs: 200, status: firstStartNote },
      { delayMs: 200, status: translating(120) },
    ],
  }),
  'compiling-pipelines': scenario({
    prepareState: 'not_prepared',
    stats: freshStats,
    startOnLoad: true,
    statusScript: [
      { delayMs: 0, status: starting },
      { delayMs: 200, status: firstStartNote },
      { delayMs: 200, status: translating(300) },
      { delayMs: 200, status: compiling(180) },
    ],
  }),
  starting: scenario({ startOnLoad: true, statusScript: [{ delayMs: 0, status: starting }] }),
  playing: scenario({ startOnLoad: true }),
  // The game plays; press STOP to see Stopping (the game takes 5 s to stop here).
  stopping: scenario({ startOnLoad: true, stopDelayMs: 5000 }),
  failed: scenario(crashed),
  // The card gave up: why, and the driver's own compiler at fault.
  // The game ended well, and frame generation made no picture in it.
  'none-generated': scenario(endedWith({ failed: false, reason: null, message: 'Play finished', generatedNone: true })),
  'card-hung': scenario({ ...endedWith({ removed: 'DXGI_ERROR_DEVICE_HUNG (0x887A0006)' }), hardware: arc12 }),
  'card-compiler': scenario(endedWith({ reason: 'access_violation', nvidiaCompiler: true })),
  'card-driver': scenario(endedWith({ reason: 'access_violation', driver: 'nvgpucomp64.dll' })),
  'card-refused': scenario(refusedCard),
  'files-missing': scenario({
    startCheck: { ...clearStart, missing: ['audio.rpf', 'data/ttdb/ui/ttdb_ui.ttpf', 'levels.rpf'], missingCount: 4 },
  }),
  'no-game': scenario({
    startCheck: {
      ...clearStart,
      missing: ['anim.rpf', 'appdata0.rpf', 'audio.rpf'],
      missingCount: 79,
      notTheGame: true,
    },
  }),
  'disk-low': scenario({
    prepareState: 'not_prepared',
    stats: freshStats,
    statusScript: firstStartScript,
    startCheck: { ...clearStart, room: { drive: 'C:', free: 3.2 * 1024 ** 3, needed: 4.99 * 1024 ** 3 } },
  }),
  'memory-short': scenario({
    startCheck: {
      ...clearStart,
      memory: { why: 'setting', has: 35.8 * 1024 ** 3, needed: 39 * 1024 ** 3, drive: 'C:' },
    },
    checks: fullChecks,
  }),
  'memory-restart': scenario({
    startCheck: {
      ...clearStart,
      memory: { why: 'restart', has: 21.2 * 1024 ** 3, needed: 39 * 1024 ** 3, drive: 'C:' },
    },
  }),
  'memory-drive': scenario({
    startCheck: { ...clearStart, memory: { why: 'drive', has: 23.4 * 1024 ** 3, needed: 39 * 1024 ** 3, drive: 'D:' } },
  }),
  'dll-gone': scenario({
    hardware: { ...hardware, gpu: 'NVIDIA GeForce RTX 4070' },
    startCheck: { ...clearStart, gone: [{ package: 'dlss', file: 'dlss\\nvngx_dlss.dll' }] },
  }),
  // A Mac with a full memory: who holds it, before PLAY.
  'mac-hungry': scenario({
    startCheck: {
      ...clearStart,
      hungry: {
        free: 9.1 * 1024 ** 3,
        wants: 21 * 1024 ** 3,
        apps: [
          { pid: 1, name: 'Google Chrome', bytes: 7.4 * 1024 ** 3 },
          { pid: 2, name: 'Slack', bytes: 1.6 * 1024 ** 3 },
          { pid: 3, name: 'Pages', bytes: 612 * 1024 ** 2 },
        ],
      },
    },
  }),
  // A Mac with 16 GB, as it is set by itself but for a large picture.
  'mac-small': scenario({
    hardware: { gpu: 'Apple M3', vramBytes: null, memoryBytes: 16 * 1024 ** 3, logicalCores: 8, os: 'macOS 26.3' },
    settings: { resolution: '2304x1440' },
  }),
  // A Mac's first start: Apple's D3DMetal is not there yet.
  'mac-no-metal': scenario({ startCheck: { ...clearStart, metal: true } }),
  'setup-problems': scenario({ checks: problemChecks }),
  'setup-full': {
    ...onCard(desktop12, { console: 'series-x' }, balanced12, measured(desktop12, 'series-x', balanced12)),
    checks: [...fullChecks, rebarOff, oldMicrocode],
  },
  'one-channel': scenario({ checks: [...okChecks, oneChannel] }),
  'settings-loaded': scenario({
    settings: { upscaler: 'fsr', upscaler_mode: 'balanced', shadow_soft_shadows: 'medium', gamma: '18' },
  }),
  'console-busy': scenario({ startOnLoad: true, statusScript: busyScript }),
  'runtime-missing': scenario({ packages: missingPackages }),
  // SETTINGS on the cards the profiles and the advice differ on.
  'card-8gb': onCard(laptop8, { console: 'series-s' }, performance8, measured(laptop8, 'series-s', performance8)),
  'card-12gb': onCard(desktop12, { console: 'series-x' }, balanced12, measured(desktop12, 'series-x', balanced12)),
  'card-unknown': onCard({ ...laptop8, gpu: null, vramBytes: null }, { console: 'series-x' }, {}, null),
  // The last game asked for more than the card has: for good, for a moment, and with other settings than now.
  'memory-over': onCard(
    laptop8,
    { console: 'series-x' },
    { ...balanced12, frame_generation: '2x' },
    {
      ...measured(laptop8, 'series-x', { ...balanced12, frame_generation: '2x' }),
      usedMb: 7609,
      budgetMb: 6848,
      over: 61,
    },
  ),
  'memory-brief': onCard(laptop8, { console: 'series-s' }, performance8, {
    ...measured(laptop8, 'series-s', performance8),
    usedMb: 7221,
    budgetMb: 7108,
    over: 1,
  }),
  'memory-changed': onCard(laptop8, { console: 'series-s' }, performance8, measured(laptop8, 'series-x', balanced12)),
  // What a player who comes from an older version sees, and the team's message.
  message: scenario({ bootstrap: { ...updated, config: sampleConfig }, message }),
  news: scenario({ bootstrap: updated }),
  'message-and-news': scenario({ bootstrap: updated, message }),
  'report-many': scenario({ ...crashed, sent: { kind: 'many' } }),
  'report-offline': scenario({ ...crashed, sent: { kind: 'failed' } }),
  'my-reports': scenario({
    myReports: [
      myReport(21, 'I was driving at night and all of a sudden, it crashed', { crash: true, sentAt: hoursAgo(1) }),
      myReport(18, 'the reflections on the cars flicker when I turn', { state: 'dev', sentAt: hoursAgo(9) }),
      myReport(16, 'shadows are too dark, especially when you go under a roof', {
        state: 'fixed',
        version: '2.2.2',
        news: true,
        sentAt: hoursAgo(26),
        answer:
          'Found and fixed: one of our shaders takes the light under roofs down to black on some cards.\n\nUntil then, put this under **Settings**, Advanced, **Options passed to the game**:\n`LEONIDA_SAMPLE_OPTION=1`',
      }),
      myReport(12, '', {
        state: 'answered',
        sentAt: hoursAgo(50),
        answer: 'Your card is full. Lower the textures one step.',
      }),
    ],
  }),
  'reports-blocked': scenario({ ...crashed, reportsBlocked: '' }),
  // The native engine: offered, chosen before its first start, preparing, ready, played without, ended badly.
  'native-offered': scenario({ nativeEngine: withNative }),
  'native-left-out': scenario({ nativeEngine: { ...noNative, leftOut: true } }),
  'native-gone': scenario({ nativeEngine: { ...noNative, gone: true } }),
  'native-held': scenario({ nativeEngine: { ...noNative, gone: true, held: true } }),
  'native-first': natively({ prepareState: 'not_prepared', nativeEngine: withNative }),
  'native-shaders': natively({
    prepareState: 'not_prepared',
    nativeEngine: withNative,
    startOnLoad: true,
    statusScript: [
      { delayMs: 0, status: starting },
      { delayMs: 200, status: { ...starting, message: '@shaders 170', done: 14_000, total: 28_000 } },
    ],
  }),
  'native-ready': natively(),
  'native-unused': natively({
    startOnLoad: true,
    statusScript: [
      { delayMs: 0, status: starting },
      {
        delayMs: 200,
        status: {
          ...starting,
          nativeUnused: 'getting ready takes 11 GB on the disk of C:\\Example\\Cache\\native\\program, and 6 are free',
        },
      },
    ],
  }),
  'native-crashed': natively(
    endedWith({ reason: 'access_violation', driver: 'nvwgf2umx.dll', native: true, reportable: true }),
  ),
  'native-no-room': natively({
    prepareState: 'not_prepared',
    nativeEngine: withNative,
    startCheck: { ...clearStart, room: { drive: 'C:', free: 6.2 * 1024 ** 3, needed: 11 * 1024 ** 3 } },
  }),
}
