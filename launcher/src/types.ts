export type Values = Record<string, string>
export type Tab = 'Play' | 'Setup' | 'Settings' | 'Runtimes' | 'Console'
export type ProcessKind = 'play' | 'shaders' | 'profile'
export type SettingsTab = 'graphics' | 'upscaling' | 'keybinds' | 'game' | 'advanced'
export type SprintMode = 'click' | 'hold' | 'tap' | 'holda'
export type PromptStyle = 'auto' | 'keys' | 'xbox' | 'playstation'
export type AutoCenterMode = 'auto' | 'off' | 'on'
export type LogFilter = 'all' | 'game' | 'shaders'
export type PresetId = 'mandy' | 'ember' | 'obsidian' | 'paper' | 'zinc' | 'chalk' | 'ink'
export type BackendPresetId = 'mandy' | 'ember' | 'obsidian' | 'paper' | 'zinc' | 'chalk'

export interface Paths {
  gameDir: string
  leonidaExe: string
  dataDir: string
  cacheDir: string
  bindings: string
  shaderReplace: string
}

export interface LaunchOptions {
  console: string
  resolution: string
  skipIntro: boolean
  streamBudget: number | null
  cardBudget: number | null
  ultimateEdition: boolean
  viceCityPack: boolean
  dlssPreset: string
  dlssInt8: string
  rt: string
  mipBias: number | null
  subrenderWorkers: number
  lazyPipelines: boolean
  ultrawide: boolean
  dstorageCacheGb: number | null
  useMfgUnlocker: boolean
  mfgUnlocker: string
  /** Mandy's advanced options: LEONIDA_* variables, NAME=value separated by ; or new lines. */
  advanced: string
}

export interface Theme {
  preset: string
  colors: Values
}

export interface Config {
  paths: Paths
  launch: LaunchOptions
  theme: Theme
  /** The launcher's language (en, fr, es, pt, de), "" to follow Windows'. */
  language: string
}

export interface Definition {
  key: string
  label: string
  description: string
  choices: string[]
  defaultDetail: string | null
  advanced: boolean
  launchOnly: boolean
}

export interface Bootstrap {
  appVersion: string
  config: Config
  configPath: string
  defaultLaunch: LaunchOptions
  definitions: Definition[]
  notice: string | null
}

export interface UpdateInfo {
  currentVersion: string
  latestVersion: string
  updateAvailable: boolean
  releaseName: string
  releaseUrl: string
  notes: string
  assetUrl: string | null
  assetSize: number | null
  checksumsUrl: string | null
  source?: string
}

export interface UpdateProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
}

export interface Hardware {
  gpu: string | null
  vramBytes: number | null
  logicalCores: number
  os: string
  /** The display driver's version (NVIDIA's own numbering on NVIDIA cards). */
  driver?: string | null
}

/** The launcher's record of the last runs (launcher-stats.json, stats.rs): Unix times in seconds. */
export interface LauncherStats {
  known?: number | null
  madeBefore?: number | null
  bad?: number | null
  ready?: number | null
  lastCheckSecs?: number | null
  lastFullPrecompileSecs?: number | null
  lastFullPrecompileAt?: number | null
  lastFullPrecompileMade?: number | null
  lastStartAt?: number | null
  lastStopAt?: number | null
}

export interface ProcessStatus {
  kind: ProcessKind
  active: boolean
  message: string
  done: number | null
  total: number | null
  failed: boolean
  /** PLAY in diagnostic mode (device-removed data on; the logs folder opens at the end). */
  diagnostic?: boolean
}

export interface LogLine {
  source: string
  text: string
}

export interface StoredLogLine extends LogLine {
  category: 'game' | 'shaders'
  timestamp: string
}

export interface Package {
  id: string
  title: string
  detail: string
  folder: string
  status: 'Verified' | 'Installed' | 'Missing'
  missing: string[]
  mismatched: string[]
}

export interface RuntimeProgress {
  id: string
  message: string
  bytes: number
  total: number | null
}

export interface PathCheckState {
  state: 'ok' | 'missing' | 'optional' | 'error'
  detail: string
}

export interface ShaderStats {
  translated: number | null
  total: number | null
  cached: number | null
  pipelines: number | null
}

export interface LiveTelemetry {
  startedAt: number | null
  fps: number | null
  frameMs: number | null
}

export interface Bindings {
  sensitivity: number
  nativeAim: boolean
  aimSensitivity: number
  invertY: boolean
  menuMouse: boolean
  prompts: PromptStyle
  keyboardDriving: boolean
  vehicleAutoCenter: AutoCenterMode
  nativeActions: boolean
  wheelWeaponSwitch: boolean
  sprintMode: SprintMode
  keys: Record<string, string[]>
}

export interface BindingsPayload {
  path: string
  exists: boolean
  bindings: Bindings
}

/** A Mesuré / Attendu value: an English template, translated, then filled from `vars`. */
export interface SetupFact {
  text: string
  vars: Record<string, string>
}

export interface SetupCheck {
  id: string
  title: string
  status: 'ok' | 'warn' | 'bad' | 'info'
  detail: string
  fix?: string | null
  admin: boolean
  reboot: boolean
  measured?: SetupFact | null
  expected?: SetupFact | null
}

export interface SaveSource {
  dataDir: string
  label: string
  slots: number
  newest: number
}

/** A file of the game folder that does not match the package's manifest (diagnostics.rs). */
export interface GameFileProblem {
  name: string
  kind: 'missing' | 'size' | 'changed' | 'unreadable'
  found: number | null
  expected: number
}

/** The full check's progress (`gamefiles-progress` events). */
export interface GameFilesProgress {
  doneFiles: number
  totalFiles: number
  doneBytes: number
  totalBytes: number
  file: string
}

/** The full check of the game's files: every SHA-256 against the manifest. */
export interface GameFilesCheck {
  state: 'ok' | 'bad' | 'cancelled' | 'noFolder'
  total: number
  problems: GameFileProblem[]
  bytes: number
  seconds: number
  checkedAt: number
}

export interface SavedLogs {
  path: string
  warning: string | null
}
