// Invented sample data for the mock backend: no real paths, captures or game log lines.
import type {
  Bootstrap,
  Config,
  Definition,
  FgTools,
  Hardware,
  LaunchOptions,
  LauncherStats,
  LogLine,
  Package,
  PrepareState,
  ProcessStatus,
  SetupCheck,
  UpdateInfo,
  Values,
} from '../types'

export const SCENARIO_NAMES = [
  'first-run',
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
  'setup-problems',
  'settings-loaded',
  'console-busy',
  'runtime-missing',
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
  update: UpdateInfo
  checks: SetupCheck[]
  hardware: Hardware
  stats: LauncherStats
  packages: Package[]
  fgTools: FgTools | null
  settings: Values
  statusScript: StatusStep[]
  /** The run is already under way when the first status listener subscribes (the screens that show a run). */
  startOnLoad: boolean
  /** How long the game takes to stop after STOP, so the Stopping screen can be seen. */
  stopDelayMs: number
}

const defaultLaunch: LaunchOptions = {
  console: 'series-x',
  resolution: '1920x1080',
  skipIntro: false,
  streamBudget: null,
  cardBudget: null,
  ultimateEdition: false,
  viceCityPack: false,
  dlssPreset: 'default',
  dlssInt8: 'off',
  rt: 'off',
  mipBias: null,
  subrenderWorkers: 4,
  lazyPipelines: false,
  ultrawide: false,
  dstorageCacheGb: null,
  useMfgUnlocker: false,
  mfgUnlocker: '',
  dlssNr: false,
  dlssNrStrength: 'default',
  displayMode: 'default',
  hdr: 'default',
  advanced: '',
}

const definitions: Definition[] = [
  {
    key: 'upscaler',
    label: 'Upscaler',
    description: 'Sample setting for the mock.',
    choices: ['Native/DLAA', 'Quality', 'Balanced', 'Performance'],
    defaultDetail: 'Quality',
    advanced: false,
    launchOnly: false,
  },
  {
    key: 'shadow_quality',
    label: 'Shadow quality',
    description: 'Sample setting for the mock.',
    choices: ['Low', 'Medium', 'High'],
    defaultDetail: 'High',
    advanced: false,
    launchOnly: false,
  },
  {
    key: 'sample_cache',
    label: 'Sample cache',
    description: 'Sample advanced setting for the mock.',
    choices: ['1.5x', '2x'],
    defaultDetail: null,
    advanced: true,
    launchOnly: true,
  },
]

const sampleConfig: Config = {
  paths: {
    gameDir: 'C:\\Example\\Game',
    leonidaExe: 'C:\\Example\\Leonida\\leonida.exe',
    dataDir: 'C:\\Example\\Data',
    cacheDir: 'C:\\Example\\Cache',
    shaderReplace: '',
  },
  launch: defaultLaunch,
  theme: { preset: 'sunset', colors: {} },
  language: 'en',
}

const emptyConfig: Config = {
  ...sampleConfig,
  paths: { gameDir: '', leonidaExe: '', dataDir: '', cacheDir: '', shaderReplace: '' },
}

function bootstrap(config: Config, notice: string | null = null): Bootstrap {
  return {
    appVersion: '1.9.0',
    config,
    configPath: 'C:\\Example\\Config\\launcher.json',
    defaultLaunch,
    definitions,
    notice,
  }
}

const upToDate: UpdateInfo = {
  currentVersion: '1.9.0',
  latestVersion: '1.9.0',
  updateAvailable: false,
  releaseName: 'Sample release 1.9.0',
  releaseUrl: '',
  notes: '',
  assetUrl: null,
  assetSize: null,
  checksumsUrl: null,
}

const newerRelease: UpdateInfo = {
  ...upToDate,
  latestVersion: '1.10.0',
  updateAvailable: true,
  releaseName: 'Sample release 1.10.0',
  notes: 'Sample notes: faster start, new themes.',
  assetUrl: 'sample-asset',
  assetSize: 12_582_912,
  checksumsUrl: 'sample-checksums',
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

const settings: Values = { upscaler: 'Quality', shadow_quality: 'High' }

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
})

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

function scenario(overrides: Partial<Scenario>): Scenario {
  return {
    bootstrap: bootstrap(sampleConfig),
    prepareState: 'prepared',
    update: upToDate,
    checks: okChecks,
    hardware,
    stats: readyStats,
    packages,
    fgTools: noFgTools,
    settings,
    statusScript: playScript,
    startOnLoad: false,
    stopDelayMs: 600,
    ...overrides,
  }
}

export const scenarios: Record<ScenarioName, Scenario> = {
  'first-run': scenario({
    bootstrap: bootstrap(emptyConfig),
    prepareState: 'unknown',
    stats: freshStats,
    checks: problemChecks,
  }),
  'update-ready': scenario({ update: newerRelease }),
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
  failed: scenario({
    startOnLoad: true,
    statusScript: [
      { delayMs: 0, status: starting },
      { delayMs: 200, status: madeBefore },
      { delayMs: 200, status: failedStatus },
    ],
  }),
  'setup-problems': scenario({ checks: problemChecks }),
  'settings-loaded': scenario({
    settings: { upscaler: 'Balanced', shadow_quality: 'Medium', sample_cache: '2x' },
  }),
  'console-busy': scenario({ startOnLoad: true, statusScript: busyScript }),
  'runtime-missing': scenario({ packages: missingPackages }),
}
