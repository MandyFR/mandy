export type ProcessKind = 'play' | 'shaders' | 'profile'
export type CrashReason =
  | 'access_violation'
  | 'device_lost'
  | 'cpp_exception'
  | 'fail_fast'
  | 'internal_error'
  | 'no_memory'
  | 'damaged_memory'
  | 'unsupported_gpu'
  | 'old_processor'
  | 'not_responding'
  | 'other'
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
  /** The PortWatch board the reference track is flown for; its preset takes the place of the options above. */
  portwatch?: 'series-x' | 'series-s' | null
  /** Only the downtown pass of PortWatch's track. */
  short?: boolean
}

export interface BenchmarkSummary {
  fps_mean: number
  /** Null where a run left no frame times behind. */
  frametime_p95_ms: number | null
  frametime_p99_ms: number | null
  /** The seconds measured; null in a report of VIrage 0.x. */
  duration_s: number | null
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
  /** The whole run's 95th and 99th percentiles, worked out from its frame times; null where it kept none. */
  percentiles: [number, number] | null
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
  winePrefix: string
  protonPath: string
}

export interface LaunchOptions {
  /** `usual`, or `native`: the second engine. */
  engine: string
  /** The player chose the engine. Until then it is picked by the card (`nativeByDefault`). */
  engineChosen: boolean
  console: string
  resolution: string
  streamBudget: number | null
  cardBudget: number | null
  dlssPreset: string
  /** The game's recording threads, 5 to 8. */
  subrenderWorkers: number
  dstorageCacheGb: number | null
  /** The textures a button makes ready ahead for the native engine: `no`, `large` or `all`. */
  texturesAhead: string
  cardTextures: string
  /** Where that cache is; empty: in the native engine's cache folder. */
  cardTexturesDir: string
  useMfgUnlocker: boolean
  mfgUnlocker: string
  /** `default` (nothing passed: the game keeps its own choice, F1 or Alt+Enter), `borderless` or `windowed`. */
  displayMode: string
  /** The display the game opens on: `last` (where it was last), `primary`, or the id of one (displays.rs). */
  gameDisplay: string
  /** That display's own name, to show while it is not connected. */
  gameDisplayName: string
  /** The most frames shown a second, generated ones too: `default` (nothing passed), `auto` (just under the screen's rate) or a number. */
  totalFrameRate: string
  /** Mandy's advanced options: LEONIDA_* variables, NAME=value separated by ; or new lines. */
  advanced: string
  /** Linux compatibility runner (`auto`, `umu`, `proton`, `wine`). */
  linuxRunner: 'auto' | 'umu' | 'proton' | 'wine'
  /** Wrap launch with Feral GameMode (`gamemoderun`). */
  useGamemode: boolean
  /** PLAY starts the game without the mods folder's mods, which stay as they are. */
  withoutMods: boolean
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
  /** The first steps are still to be shown: in a first config alone, until their Continue. */
  firstSteps?: boolean
  /** HDR was on in the launcher and off in F1 when the two became one setting: said until the notice is closed. */
  hdrLeftOff?: boolean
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
  /** The notice that says so was closed or used. */
  countSaid?: boolean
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
  /** The version of the Mandy in that folder, when this exe is a newer one saved beside it. */
  older?: string | null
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
  /** Its choices that the native engine has too; null when the setting does nothing there. */
  native?: string[] | null
  /** `defaultDetail` with the native engine, where it is another. */
  nativeDefault?: string | null
}

/** `native_engine`: the native engine on this PC. */
export interface NativeEngine {
  /** Its programs lie beside leonida.exe: it can be chosen. */
  there: boolean
  /** The last update left them out: an antivirus, as a rule, did not let one be written. */
  leftOut?: boolean
  /** It was here, and its program is not any more. */
  gone?: boolean
  /** A newer one is not in its place yet: Windows refused a file. */
  held?: boolean
  /** The bytes it made in the cache folder. */
  made: number
  /** The folder with the copies of the saves it makes before it has them. */
  copies: string
}

/** The textures made ready ahead for the native engine (textures.rs); `textures-progress` events too. */
export interface TexturesAhead {
  /** They can be made here: the engine is there, on Windows. */
  there: boolean
  /** The bytes there are, with those a game kept as it was played. */
  made: number
  /** `C:`, and the bytes free there; null when it does not say. */
  drive: string
  free: number | null
  running: boolean
  /** So many of so many textures, and about so many seconds more; all 0 until it is known. */
  done: number
  of: number
  left: number
  /** These are all there. */
  ready: 'large' | 'all' | null
  /** Why the last one ended early: `game`, `room`, or the engine's own words; null after a pause. */
  why: string | null
}

/** The textures the card unpacks itself, kept by the native engine while one plays (card_textures.rs). */
export interface CardTextures {
  /** This PC's engine can use them. */
  there: boolean
  folder: string
  bytes: number
  /** `C:`, and the bytes free there; null when it does not say. */
  drive: string
  free: number | null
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
  /** The launcher was built with the addresses of Mandy (or has kept some): it can look for updates. */
  knowsPlaces?: boolean
  /** It was built with the relay's address: a bug report can be sent, not only saved. */
  sendsReports?: boolean
}

/** A text by language; English is always there. */
export type Texts = Record<string, string>

/** The team's message to every player (message.rs): plain text, and a button to Mandy's Discord, site or GitHub at most. */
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
  assetSize: number | null
  /** After an install that leaves this launcher open (Linux): the game's runtime that is there now. */
  installed?: string
}

/** A version the player can go back to, and the day it came out, `2026-12-25` (updater.rs `Older`). */
export interface OlderVersion {
  version: string
  date: string
}

/** A Mandy zip the player gave (updater.rs `GivenZip`). */
export interface GivenZip {
  path: string
  version: string
  currentVersion: string
  /** `official`: the published file. `unknown`: nobody could tell. `another`: that version has another file. */
  origin: 'official' | 'unknown' | 'another'
  /** It is before the version that runs. */
  older: boolean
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
  platform?: string
  gpu: string | null
  /** The card's PCI vendor (0x10de: NVIDIA), when the adapter said. */
  vendor?: number | null
  /** The RTX series (20 to 50) of an NVIDIA card whose name does not say it. */
  series?: number | null
  vramBytes: number | null
  /** A Mac's memory, the card's too (hardware.rs); not said of a PC. */
  memoryBytes?: number | null
  logicalCores: number
  os: string
  /** The display driver's version (NVIDIA's own numbering on NVIDIA cards). */
  driver?: string | null
  /** Resizable BAR (rebar.rs): `never` is a card made before it; none for a card nothing is known of. */
  rebar?: 'on' | 'old-windows' | 'off' | 'never' | 'unknown' | null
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
  /** The folder `folder` lies in where that is not leonida.exe's: on a Mac Mandy's own (runtimes.rs `here`). */
  root?: string
}

export interface RuntimeProgress {
  id: string
  message: string
  bytes: number
  total: number | null
}

/** The kinds of the Mods page, in the catalogue's words (src-tauri/catalogue/mods.json). */
export type ModKind = 'menu' | 'camera' | 'driving' | 'picture' | 'sound' | 'world' | 'comfort' | 'multiplayer'

/** Why a mod cannot be installed yet (mods.rs `Waits`): not checked in the game, or a file nobody can trace to its code. */
export type ModWaits = 'trial' | 'source'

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

/** What a key of Mandy's own does while the game is played (mods.rs `Use`). */
export type OwnKeyUse =
  'menu' | 'panel' | 'trainer' | 'onFoot' | 'mouse' | 'firstPerson' | 'vehicleCamera' | 'online' | 'game'

/** A key of a mod that something else reads too: Mandy (`ours`), or the mod of the folder named in `with` (its id). */
export interface ModClash {
  key: string
  ours: OwnKeyUse | null
  with: string | null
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
  /** The licence the repository gives (an SPDX name); empty when it gives none. */
  licence: string
  /** What it brings, in a few words. */
  pitch: ModTexts
  description: ModTexts
  /** The key it opens or works with; null for a mod without one. */
  key: string | null
  /** Its keys that Mandy, or another mod of the folder, reads too. */
  clashes: ModClash[]
  /** The release its author has out, when it is newer than the one checked here; else null. */
  latest: string | null
  /** The version of Mandy this release was used in by the maintainers; null while they did not. */
  tried: string | null
  /** Why it is pending; null for a mod that can be installed. */
  waits: ModWaits | null
  /** Files the mod needs in the mods folder that another mod brings (ViceHook.dll). */
  needs: string[]
  /** The catalogue's mods that bring them (ids). */
  needsMods: string[]
  /** What it needs that is not in the mods folder, or is off. */
  missingNeeds: string[]
  /** The catalogue's mods that bring what is missing (ids). */
  missingMods: string[]
  /** The download, in bytes. */
  size: number
  /** No checked SHA-256 in the catalogue yet: never downloaded, the card says why (`waits`). */
  pending: boolean
  /** No longer offered: listed only where it is installed, to be removed (mods.rs `Mod::withdrawn`). */
  withdrawn?: boolean
  /** What players met with this version (mods.rs `Mod::caution`). */
  caution?: ModTexts | null
  state: ModState
  installedVersion: string | null
  /** The launcher's files of a changed install that are missing or no longer as written. */
  changed: string[]
  /** Its files the game loads by itself: they can be turned off; none for a mod another one loads. */
  files: string[]
  /** They are off. */
  off: boolean
  /** All its files there, or those the catalogue names: the search looks in them. */
  parts: string[]
}

/** A mod of the folder that is not the catalogue's (mods/switch.rs). */
export interface ModFile {
  name: string
  enabled: boolean
  size: number
  /** It is there twice, on and off: it cannot be switched. */
  conflict: boolean
}

/** Which mods are on, under a name (mods/profiles.rs); `Default` is the one there is from the start. */
export interface ModProfiles {
  active: string
  saved: string[]
  /** A change of profile was cut short: it is put back before anything else. */
  pending: boolean
}

export type ModProfileAction =
  { kind: 'create' | 'select' | 'rename'; name: string } | { kind: 'delete' } | { kind: 'restore' }

/** A mod the player brought from elsewhere (mods/import.rs `Status`). */
export interface ImportedMod {
  id: string
  name: string
  /** Empty when the mod does not say it. */
  version: string
  /** The file or folder it came in; empty for one the player had put there by hand. */
  from: string
  size: number
  /** The files the game loads it by: they can be turned off. */
  files: string[]
  off: boolean
  /** Its files that are missing, or whose code was changed. */
  changed: string[]
  /** The files of other mods it runs on. */
  needs: string[]
  /** Those of them that are missing, or off. */
  missingNeeds: string[]
  /** All its files: the search looks in them. */
  parts: string[]
}

/** Why what the player gave is not imported (mods/import.rs `Why`). */
export type ModRefusalWhy =
  | 'several'
  | 'archive'
  | 'damaged'
  | 'password'
  | 'program'
  | 'installer'
  | 'nested'
  | 'nothing'
  | 'path'
  | 'link'
  | 'bomb'
  | 'tooBig'
  | 'twice'
  | 'notLoadable'
  | 'luaManifest'
  | 'mandy'
  | 'mandyFile'
  | 'windowsFile'
  | 'otherMod'
  | 'byHand'
  | 'inTheWay'
  | 'alreadyThere'
  | 'host'
  | 'hostOff'

/** A mod of the catalogue the page can show. */
export interface ListedMod {
  id: string
  name: string
}

export interface ModRefusal {
  why: ModRefusalWhy
  /** The file it is about. */
  file: string
  /** The mod whose file it is already. */
  owner: string | null
  /** The catalogue's mod that brings what is missing. */
  listed: ListedMod | null
}

/** What an import would do, shown before anything is written (mods/import.rs `Look`). */
export interface ModLook {
  name: string
  /** Empty when the mod does not say it. */
  version: string
  from: string
  folder: string
  /** Where each file goes in the mods folder; `kept` is a file of the player's that stays as it is. */
  files: { to: string; size: number; change: 'new' | 'replaced' | 'kept' }[]
  /** What is in there and does not go in. */
  left: string[]
  /** The version that is there and leaves. */
  replaces: { name: string; version: string } | null
  /** Files of that version the new one no longer has: they go, or stay because they were changed. */
  removed: string[]
  stays: string[]
  listed: ListedMod | null
  /** Names what was looked at: the import does this and nothing else. */
  digest: string
}

/** A source of mods the player added (mods/sources). */
export interface ModSource {
  url: string
  name: string
}

/** A mod a source offers; nobody of the project checked it. */
export interface ModOffer {
  id: string
  title: string
  author: string
  version: string
  /** `2026-12-20`; empty when it is not said. */
  date: string
  summary: string
  page: string | null
  /** What the launcher can download; without it there is only the page. */
  file: { name: string; size: number | null; sha256: string | null } | null
}

/** What an update or a repair does to the files of the mods folder (mods.rs `Changes`). */
export interface ModChanges {
  added: string[]
  replaced: string[]
  /** The player changed them: they stay. */
  kept: string[]
  removed: string[]
  /** Names all of it: the install does this and nothing else. */
  digest: string
}

export type ModAnswer = { kind: 'ready'; look: ModLook } | { kind: 'refused'; refusal: ModRefusal }

export interface ModsReport {
  /** The mods folder leonida.exe loads. */
  folder: string
  mods: ModStatus[]
  imported: ImportedMod[]
  others: ModFile[]
  /** Null when their file cannot be read. */
  profiles: ModProfiles | null
  order: ModOrder
  recovery: ModRecovery
  history: ModHistory
  /** The mods with settings of their own: the first of each one's `files`. */
  settings: string[]
}

/** A `key=value` of a mod's .ini file (mods/ini.rs `Entry`). */
export interface ModSetting {
  /** Empty before the file's first section. */
  section: string
  key: string
  /** Which of the section's lines with this key. */
  nth: number
  value: string
}

/** A settings file of a mod (mods/options.rs `Sheet`). */
export interface ModSheet {
  path: string
  /** Names the file as it was read: it is written only while it is still that one. */
  sha256: string
  entries: ModSetting[]
}

/** A file of the mods folder the game loads, and the mod's name. */
export interface ModOrderRow {
  name: string
  title: string
  on: boolean
}

/** The order the game loads them in (mods/order.rs). */
export interface ModOrder {
  /** Those the player may order, as the game loads them. */
  rows: ModOrderRow[]
  /** They load before the game, whatever the order. */
  first: ModOrderRow[]
  /** Loaded by another mod, its `host`. */
  hosted: { title: string; host: string }[]
  /** The player made an order; otherwise it is by name. */
  own: boolean
}

/** What to try when a mod spoils the game (mods/recovery.rs). */
export interface ModRecovery {
  /** The last game ended with an error while mods were on, and the player was not asked about it yet. */
  failed: boolean
  /** The mod that came in last, or was updated last, of those that are on. */
  last: { name: string; files: string[] } | null
  /** What going back to the mods of the last game that ended well turns on and off; null when none did yet. */
  good: { on: string[]; off: string[]; gone: string[] } | null
}

/** What a change of the mods folder did (mods/history.rs `What`). */
export type ModChangeKind =
  'install' | 'update' | 'remove' | 'on' | 'off' | 'import' | 'adopt' | 'back' | 'settings' | 'good'

/** What can be taken back (mods/history.rs). */
export interface ModHistory {
  /** The last change, which "Undo" takes back; null when there is none. */
  undo: { what: ModChangeKind; name: string } | null
  /** The version each mod had before its last update; `at` is when it was replaced (Unix, in seconds). */
  versions: { id: string; name: string; version: string; at: number }[]
  /** What it takes on the disk, and the most it may. */
  bytes: number
  most: number
}

/** An install's or a removal's answer: the new state, and the launcher's files it kept because they changed since. */
export interface ModsOutcome {
  report: ModsReport
  kept: string[]
}

/** A connected display (displays.rs). */
export interface GameDisplay {
  id: string
  /** The monitor's own name, empty where it has none. */
  name: string
  /** In physical pixels. */
  width: number
  height: number
  primary: boolean
  /** Windows' number for it. */
  number: number
  /** A Mac's own screen; not on a PC. */
  builtin?: boolean
}

/** The latest release in a mod's repository (mods/releases.rs). */
export interface ModRelease {
  tag: string
  /** Newer than the version there is; null when the two cannot be compared. */
  newer: boolean | null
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

/** An answer about the saves (pcsetup.rs `SavesAnswer`): a code, and what goes in its sentence (`savesAnswer.ts`). */
export interface SavesAnswer {
  code:
    | 'imported'
    | 'putBack'
    | 'usable'
    | 'gameRuns'
    | 'noSaves'
    | 'noStory'
    | 'own'
    | 'held'
    | 'notCopied'
    | 'setAside'
    | 'inUse'
    | 'readOnly'
    | 'noDataFolder'
  /** `imported`, `putBack`: where what was there before is now, null when there was none; else the folder it is about. */
  folder: string | null
  /** `imported`: that folder is in the list of the saves found, for it holds a save of the story. */
  listed: boolean
  /** What Windows said, in its own language. */
  detail: string | null
}

/** Where a source of saves was found (pcsetup.rs, SaveKind): the card names it from this. */
export type SaveKind =
  | 'mandy15'
  | 'mandy2'
  | 'before'
  | 'mandyCopy'
  | 'beforeOnline'
  | 'beforeNative'
  | 'setAside'
  | 'vodka'
  | 'folder'
  | 'chosen'

export interface SaveSource {
  /** The saves folder Import copies (a `7952987A\saves`, a `saves-backup-*`, an `online\saves-*`, or one save of
   * `saves-set-aside`, which goes back alone). */
  savesDir: string
  kind: SaveKind
  /** The folder's name, for a `folder`, a `chosen` or a `before` (used by Mandy before) source; the date a `beforeOnline` or `beforeNative`
   * was made, as its folder writes it (`2026-12-21_213005`, this PC's time); empty otherwise. */
  label: string
  slots: number
  /** Newest save, seconds since 1970. */
  newest: number
  /** When a `mandyCopy` or a `beforeOnline` was made, seconds since 1970; 0 otherwise. */
  copied: number
  /** The size of a `setAside` save, in bytes; 0 otherwise. */
  bytes: number
  /** The title the game shows for the newest story save (read from its header), without its "(Auto)", or null when it
   * does not read. */
  title: string | null
  /** That save is an autosave (its title began with "(Auto)"): the row says so on its right. */
  auto: boolean
  /** The source holds the same story saves as Mandy's own (the newest version of each slot has the same content). */
  current: boolean
  /** The data folder these saves are in, when it is one of Mandy's own: it can be used as it is. */
  dataDir: string | null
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
export type SentReport =
  | { kind: 'sent'; number: number }
  | { kind: 'many' | 'failed' | 'development' }
  /** The team takes no more from this player; `said`: its words, empty for none of its own. */
  | { kind: 'banned'; said: string }

/** `my_reports`: a report this player sent, and where the team is with it. */
export interface MyReport {
  number: number
  /** In seconds since 1970. */
  sentAt: number
  /** The start of what the player wrote. */
  about: string
  crash: boolean
  /** The cause is searched; it is being corrected; it is; there was nothing to correct. */
  state: 'looking' | 'dev' | 'fixed' | 'answered'
  /** The version its correction comes with, once `fixed`. */
  version: string
  /** The team's answer, with Discord's own `**bold**` and `code`. */
  answer: string
  /** The team did something of it since the player last looked. */
  news: boolean
  /** What the relay knows this launcher by when the player writes back; empty for one sent before that was there. */
  key: string
  /** What the player added last, since `answer` if there is one; empty until they do. */
  back: string
  /** Which bug it is (`BugReport.bug`); empty for one sent before that was kept. */
  bug: string
}

/** `write_back`: how it went. `late`: it is fixed in a later version, or there is a newer answer. */
export type WrittenBack =
  | { kind: 'sent' | 'many' | 'late' | 'failed' | 'development' }
  | { kind: 'banned'; said: string }

export interface SavedLogs {
  path: string
  warning: string | null
}

/** The pipelines on record were made for this exe, card, driver and Direct3D, in this cache folder (stats.rs `PreparedFor`). */
export interface PreparedFor {
  exeSha256: string
  gpu: string
  driver: string
  /** The cache folder as configured; "" in records from before it was kept (and when none was configured). */
  cacheDir: string
  /** The Direct3D 12 the game ran on; "" in records from before it was kept. */
  direct3d: string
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
  /** Pictures a second of the last game, computed and shown (on a Mac). */
  lastPictures?: [number, number] | null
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
  /** How much of the step’s time is over, in thousandths, where the backend is told it (process.rs `precompile_share`). */
  share?: number | null
  failed: boolean
  /** PLAY in diagnostic mode (device-removed data on; the logs folder opens at the end). */
  diagnostic: boolean
  /** Why a failed run ended; null otherwise. */
  reason: CrashReason | null
  /** PLAY only, set at every end: seconds played. */
  playedSecs: number | null
  /** PLAY only, when it failed: the mods the game had loaded. */
  mods?: string[]
  /** PLAY only, when it crashed: the mod whose code is among the calls it stopped in. */
  modAtFault?: string | null
  /** PLAY that crashed: the game's file whose copy did not finish, with both sizes. */
  shortFile?: string | null
  /** PLAY that failed: the game's file the native engine found damaged on the drive. */
  damagedFile?: string | null
  /** It ended on something the team can look into: a report on it can be sent. */
  reportable?: boolean
  /** What the game itself gave up with, in English (`gameSaid`). */
  said?: string | null
  /** Why the shaders were not prepared, in the game's English words. */
  unmadeWhy?: string | null
  /** Why the graphics card was lost, as DXGI names it: `DXGI_ERROR_DEVICE_HUNG (0x887A0006)`. */
  removed?: string | null
  /** By how much the clocks of the card that was lost were raised, core and memory: `+250 / +1000 MHz`. */
  raisedClocks?: string | null
  /** It crashed in the shader compiler of NVIDIA's driver. */
  nvidiaCompiler?: boolean
  /** It crashed in NVIDIA's driver with its Smooth Motion at work. */
  smoothMotion?: boolean
  /** The part of the graphics card's driver it crashed in: `nvgpucomp64.dll`. */
  driver?: string | null
  /** PLAY only: DLSS's frame generation was on and made no picture in all this game. */
  generatedNone?: boolean
  /** PLAY only: the native engine plays, or played. */
  native?: boolean
  /** PLAY only: why the usual engine plays although the native one was chosen, in English (`nativeSaid`). */
  nativeUnused?: string | null
}

/** `start_check`: what the player is asked before a start. */
export interface StartCheck {
  /** The game's archives that are not in its folder: the first names, and how many there are. */
  missing: string[]
  missingCount: number
  /** How many archives the whole game has. */
  archives: number
  /** So many are missing that there is no game to start: a refusal, not a question. */
  notTheGame: boolean
  /** The archive whose copy did not finish, with its sizes: `levels.rpf (20.6 / 76.2 GB)`. */
  short?: string | null
  /** The drive without the room for the preparation this start begins with (bytes). */
  room: { drive: string; free: number; needed: number } | null
  /**
   * What Windows lacks to give the game its memory (page_file.rs): RAM and page file together, in bytes. `setting` is a
   * page file PC SETUP puts right, `restart` one put right that Windows does not use yet, `drive` a drive with no room.
   */
  memory: { why: 'setting' | 'restart' | 'drive'; has: number; needed: number; drive: string } | null
  /** The runtime packages' DLLs that are not there: one for each package, under leonida.exe's folder. */
  gone: { package: string; file: string }[]
  /** A Mac with less memory free than the game takes, and the programs that hold much of it (hungry.rs); else null. */
  hungry: Hungry | null
  /** A Mac's Mandy without Apple's D3DMetal, which the player gets from Apple (mac_parts.rs): nothing starts before. */
  metal: boolean
}

/** What is free of a Mac's memory, what the game would take, and who holds the most of it, in bytes. */
export interface Hungry {
  free: number
  wants: number
  apps: { pid: number; name: string; bytes: number }[]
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
