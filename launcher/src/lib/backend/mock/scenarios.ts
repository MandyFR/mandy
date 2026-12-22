// Invented sample data for the mock backend: no real paths, captures or game log lines.
import type {
  Bootstrap,
  Config,
  FgTools,
  Hardware,
  LaunchOptions,
  LauncherStats,
  LogLine,
  Package,
  PrepareState,
  ProcessStatus,
  SentReport,
  SetupCheck,
  TeamMessage,
  UpdateInfo,
  Values,
  VideoMemory,
} from '../types'
import { definitions } from './definitions'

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
  /** The team's message to show, if any. */
  message: TeamMessage | null
  /** What the relay says to a report. Nothing leaves a mock. */
  sent: SentReport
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
  dlssPreset: 'default',
  textureSharpness: 'default',
  subrenderWorkers: 6,
  dstorageCacheGb: null,
  useMfgUnlocker: false,
  mfgUnlocker: '',
  displayMode: 'default',
  hdr: 'off',
  advanced: '',
}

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
  shortcutsAsked: true,
  newsSeen: '2.2.0',
}

const emptyConfig: Config = {
  ...sampleConfig,
  paths: { gameDir: '', leonidaExe: '', dataDir: '', cacheDir: '', shaderReplace: '' },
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

const crashed: Partial<Scenario> = {
  startOnLoad: true,
  statusScript: [
    { delayMs: 0, status: starting },
    { delayMs: 200, status: madeBefore },
    { delayMs: 200, status: failedStatus },
  ],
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

function scenario(overrides: Partial<Scenario>): Scenario {
  return {
    bootstrap: bootstrap(sampleConfig),
    prepareState: 'prepared',
    update: upToDate,
    message: null,
    sent: { kind: 'sent', number: 3 },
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
const performance8: Values = { upscaler: 'dlss', upscaler_mode: 'balanced', texture_detail: '1 level down' }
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
  ...bootstrap({ ...sampleConfig, newsSeen: '2.1.4' }),
  appVersion: '2.2.0',
  liveCount: true,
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
  failed: scenario(crashed),
  'setup-problems': scenario({ checks: problemChecks }),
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
}
