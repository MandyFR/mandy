export type ProcessKind = 'play' | 'shaders' | 'profile'
export type CrashReason =
  'access_violation' | 'device_lost' | 'cpp_exception' | 'fail_fast' | 'internal_error' | 'unsupported_gpu' | 'other'
export type PrepareState = 'prepared' | 'not_prepared' | 'new_driver' | 'unknown'

export type Values = Record<string, string>

export interface BenchmarkVariant {
  resolution: string
  profile: string
  upscaler: string
  upscalerMode: string
  textureDetail: string
}

export interface BenchmarkRequest {
  track: string
  repeats: number
  warmup: boolean
  uncapped: boolean
  note: string
  variants: BenchmarkVariant[]
}

export interface BenchmarkSummary {
  fps_mean: number
  frametime_p95_ms: number
  frametime_p99_ms: number
}

export interface BenchmarkRun {
  id: string
  batch: string
  variant: number
  repeat: number
  warmup: boolean
  warmed: boolean
  started: number
  duration: number | null
  track: string
  trackHash: string | null
  note: string
  status: string
  message: string | null
  settings: Values
  mandy: string
  virage: string
  adapter: string | null
  summary: BenchmarkSummary | null
  passes: { name: string; summary: BenchmarkSummary | null }[]
}

export interface BenchmarkOverview {
  active: boolean
  runs: BenchmarkRun[]
}

export interface Paths {
  gameDir: string
  leonidaExe: string
  dataDir: string
  cacheDir: string
  shaderReplace: string
}

export interface LaunchOptions {
  console: string
  resolution: string
  skipIntro: boolean
  streamBudget: number | null
  cardBudget: number | null
  dlssPreset: string
  /** `default` (nothing passed: the game's own textures), `auto-soft` or `auto` (LEONIDA_MIP_BIAS). */
  textureSharpness: string
  /** The game's recording threads, 5 to 8. */
  subrenderWorkers: number
  dstorageCacheGb: number | null
  useMfgUnlocker: boolean
  mfgUnlocker: string
  /** `default` (nothing passed: the game keeps its own choice, F1 or Alt+Enter), `borderless` or `windowed`. */
  displayMode: string
  /** `off` (the game's default) or `on` (LEONIDA_HDR=1). */
  hdr: string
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
  /** The launcher's language (en, fr, es, pt, de, ru), "" to follow Windows'. */
  language: string
  /**
   * The first start asked whether to make the Desktop and Start menu shortcuts, whatever the answer: not asked again. An
   * older config without it reads false (asked once).
   */
  shortcutsAsked: boolean
  /**
   * The folder Mandy installed itself in when the player chose one (`selfinstall.rs`); empty or absent: the default
   * folder, or not installed yet.
   */
  installDir?: string
  /**
   * The start's notice "Saves found on this PC: import them?" was closed or used: not shown again. An older config
   * without it reads false.
   */
  savesOffered?: boolean
  /**
   * What choosing PS5 Pro replaced, by key (a settings.ini key, or `dlssPreset`): the values before and the ones it wrote.
   * Absent while it is not on.
   */
  ps5ProReplaced?: { before: Values; wrote: Values } | null
  /**
   * The player's own values of the settings a profile sets (`PROFILE_KEYS`), from before a profile was chosen: "Custom"
   * puts them back. Absent while no profile replaced any.
   */
  ownSettings?: Values | null
  /** The last version whose news were closed; '' or absent in a config of a launcher that had none. */
  newsSeen?: string
  /** The ids of the team's messages already closed, the newest last. */
  messagesSeen?: string[]
  /** Count this player's games by version (live_count.rs); absent reads as on. */
  countPlays?: boolean
}

/**
 * The first start's install decision: `offer` shows the install box (`copy` the release files beside the exe, or
 * `download` this version's release for the standalone exe), `extractZip` says to extract the zip first.
 */
export interface SelfInstallStatus {
  state: 'installed' | 'offer' | 'extractZip' | 'skip'
  mode: 'copy' | 'download' | null
  /** `Mandy` on the system drive (`C:\\Mandy`). */
  defaultDir: string
  currentDir: string
  /** The fixed drives and their free space (the box's quick choices). */
  drives?: SelfInstallDrive[]
  /** Under this many free bytes on the program's drive the box warns (without blocking). */
  lowSpaceBytes?: number
  /**
   * The exe already runs from its install folder without the program beside it (the standalone Mandy.exe saved straight
   * into `C:\\Mandy`): the download goes into that folder (`currentDir`), pre-chosen.
   */
  inPlace?: boolean
}

export interface SelfInstallDrive {
  /** `C:\\`. */
  root: string
  freeBytes: number
  totalBytes: number
}

/** Where an install in a chosen place goes (`<place>\\Mandy`) and the free space on its drive. */
export interface SelfInstallTarget {
  dir: string
  freeBytes: number | null
}

/** The installed launcher's first start: where it is, and the old copy it could not remove (null: all removed). */
export interface SelfInstallDone {
  installedDir: string
  leftover: string | null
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
  /** Absent (an older backend, the tests' fixtures): installed. */
  selfInstall?: SelfInstallStatus
  /** This launcher can count its games by version (it has a relay to tell): the switch is shown. */
  liveCount?: boolean
}

/** A text by language; English is always there. */
export type Texts = Record<string, string>

/** The team's message to every player (message.rs): plain text, and a button to Mandy's Discord or GitHub at most. */
export interface TeamMessage {
  id: string
  title: Texts
  text: Texts
  button: { label: Texts; url: string } | null
  /** Its first day, in seconds since 1970. */
  date: number | null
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
}

export interface UpdateProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
  /** The standalone launcher's own release was not found: the latest is installed instead (stage `fallback`). */
  fallback?: SelfInstallFallback
}

/** The version a standalone launcher asked for, and the latest release it installs instead. */
export interface SelfInstallFallback {
  wanted: string
  latest: string
}

export interface Hardware {
  gpu: string | null
  /** The card's PCI vendor (0x10de: NVIDIA), when the adapter said. */
  vendor?: number | null
  /** The RTX series (20 to 50) of an NVIDIA card whose name does not say it. */
  series?: number | null
  vramBytes: number | null
  logicalCores: number
  os: string
  /** The display driver's version (NVIDIA's own numbering on NVIDIA cards). */
  driver?: string | null
}

/** The launcher's record of the last runs (launcher-stats.json, stats.rs): Unix times in seconds. */

export interface LogLine {
  source: string
  text: string
}

export interface Package {
  id: string
  title: string
  detail: string
  folder: string
  status: 'Verified' | 'Installed' | 'Missing'
  missing: string[]
  mismatched: string[]
  /**
   * Installed only when asked for (Intel's XeSS, when XeFG is the frame generator): left out of Install All, of the
   * automatic install and of what PC SETUP counts as missing. runtimes.rs always sends it; absent reads as false.
   */
  onRequest?: boolean
  /** The `open_link` name of the licence its files fall under (runtimes.rs `license`). */
  license?: string | null
}

export interface RuntimeProgress {
  id: string
  message: string
  bytes: number
  total: number | null
}

/** The kinds of the Mods page, in the catalogue's words (src-tauri/catalogue/mods.json). */
export type ModKind = 'menu' | 'camera' | 'picture' | 'scripts' | 'multiplayer' | 'world'

/** Where a mod is (mods.rs `State`): byHand is a mod whose files are there without the launcher's record of them. */
export type ModState = 'notInstalled' | 'installed' | 'update' | 'changed' | 'byHand'

/** A catalogue text in the launcher's six languages. */
export interface ModTexts {
  en: string
  fr: string
  de: string
  es: string
  pt: string
  ru: string
}

export interface ModStatus {
  id: string
  name: string
  author: string
  kind: ModKind
  /** The release tag the catalogue installs. */
  version: string
  /** The mod's official repository. */
  repo: string
  description: ModTexts
  /** Files the mod needs in the mods folder that another mod brings (ViceHook.dll). */
  needs: string[]
  missingNeeds: string[]
  /** The download, in bytes. */
  size: number
  /** No checked SHA-256 in the catalogue yet: shown as coming soon, never downloaded. */
  pending: boolean
  /** No longer offered: listed only where it is installed, to be removed (mods.rs `Mod::withdrawn`). */
  withdrawn?: boolean
  state: ModState
  installedVersion: string | null
  /** The launcher's files of a changed install that are missing or no longer as written. */
  changed: string[]
}

export interface ModsReport {
  /** The mods folder leonida.exe loads. */
  folder: string
  mods: ModStatus[]
}

/** An install's or a removal's answer: the new state, and the launcher's files it kept because they changed since. */
export interface ModsOutcome {
  report: ModsReport
  kept: string[]
}

export interface ModProgress {
  id: string
  bytes: number
  total: number | null
}

export interface PathCheckState {
  state: 'ok' | 'missing' | 'optional' | 'error'
  detail: string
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

/** Where a source of saves was found (pcsetup.rs, SaveKind): the card names it from this. */
export type SaveKind = 'mandy15' | 'mandy2' | 'mandyCopy' | 'vodka' | 'folder' | 'chosen'

export interface SaveSource {
  /** The saves folder Import copies (a `7952987A\saves` or a `saves-backup-*`). */
  savesDir: string
  kind: SaveKind
  /** The folder's name, for a `folder` or a `chosen` source; empty otherwise. */
  label: string
  slots: number
  /** Newest save, seconds since 1970. */
  newest: number
  /** When a `mandyCopy` was set aside, seconds since 1970; 0 otherwise. */
  copied: number
  /** The title the game shows for the newest story save (read from its header), without its "(Auto)", or null when it
   * does not read. */
  title: string | null
  /** That save is an autosave (its title began with "(Auto)"): the row says so on its right. */
  auto: boolean
  /** The source holds the same story saves as Mandy's own (the newest version of each slot has the same content). */
  current: boolean
}

/** Mandy's own story save, the one the game loads now (pcsetup.rs, CurrentSave). */
export interface CurrentSave {
  /** Story save slots in Mandy's data folder; 0: none. */
  slots: number
  /** Newest save, seconds since 1970; 0 without one. */
  newest: number
  /** Its title without "(Auto)", or null when it does not read. */
  title: string | null
  /** It is an autosave. */
  auto: boolean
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

/**
 * `prepare_report`: a bug report as it would be sent, already without what names the player (scrub.rs). The backend
 * keeps it: what is sent or saved is this one, with what the player adds.
 */
export interface BugReport {
  v: string
  /** What tells one bug from another; `manual` for one the player reports by hand. */
  bug: string
  title: string
  pc: string
  log: string
}

/** `send_report`: how it went. `development` is a launcher that is not a released one, which sends nothing. */
export type SentReport = { kind: 'sent'; number: number } | { kind: 'many' | 'failed' | 'development' }

export interface SavedLogs {
  path: string
  warning: string | null
}

/** The pipelines on record were made for this exe, card and driver, in this cache folder (stats.rs `PreparedFor`). */
export interface PreparedFor {
  exeSha256: string
  gpu: string
  driver: string
  /** The cache folder as configured; "" in records from before it was kept (and when none was configured). */
  cacheDir: string
}

/** How much of the card's memory the last game took at its tightest moment (video_memory.rs). */
export interface VideoMemory {
  gpu: string
  driver: string
  /** In use, and what Windows let the game have, at that moment. */
  usedMb: number
  budgetMb: number
  /** How many times the game said its figures, and how many of those over its budget. */
  samples: number
  over: number
  at: number
  /** The settings it was measured with; one that is not there was at its default. */
  settings: Values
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
  /** Absent until a game ran for a minute or so. */
  videoMemory?: VideoMemory | null
  preparedFor: PreparedFor | null
}

/** A `process-status` event (process.rs `Status`). */
export interface ProcessStatus {
  kind: ProcessKind
  active: boolean
  message: string
  done: number | null
  total: number | null
  failed: boolean
  /** PLAY in diagnostic mode (device-removed data on; the logs folder opens at the end). */
  diagnostic: boolean
  /** Why a failed run ended; null otherwise. */
  reason: CrashReason | null
  /** PLAY only, set at every end: seconds played. */
  playedSecs: number | null
  /** PLAY only, when it failed: the mods the game had loaded. */
  mods?: string[]
  /** It ended on something the team can look into: a report on it can be sent. */
  reportable?: boolean
}

/** `prepare_status`: whether the pipelines on record fit this exe, card and driver. */
export interface PrepareStatus {
  state: PrepareState
}

/** `leonida recommend`: one proposed setting beside what is set now. */
export interface RecommendLine {
  key: string
  launcher_option: string | null
  current: string
  proposed: string
  change: boolean
  reason: string
}

/** `leonida recommend`: the settings that work best on this PC beside what is set now. */
export interface RecommendReport {
  new_install: boolean
  answer: string | null
  settings: RecommendLine[]
  changes: number
  hardware: { summary: string }
}

/** A tool found beside the game (an MFG Unlocker or OptiScaler). */
export interface FgTool {
  path: string
  version: string | null
}

/** `leonida fg-tools --json`: what the game would find for frame generation and what it would do with it. */
export interface FgTools {
  card: string
  mfg_unlocker: FgTool | null
  optiscaler: FgTool | null
  lines: { level: 'info' | 'warn'; text: string }[]
  summary: string
}
