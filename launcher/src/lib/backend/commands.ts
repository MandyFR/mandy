import type {
  Bootstrap,
  BugReport,
  BenchmarkOverview,
  BenchmarkRequest,
  Config,
  FgTools,
  GameFilesCheck,
  GivenZip,
  OlderVersion,
  Hardware,
  LauncherStats,
  GameDisplay,
  ModAnswer,
  ModProfileAction,
  ModChanges,
  ModOffer,
  ModRelease,
  ModSetting,
  ModSheet,
  ModSource,
  ModsOutcome,
  ModsReport,
  MyReport,
  NativeEngine,
  Package,
  Paths,
  PrepareState,
  PrepareStatus,
  ProcessKind,
  RecommendReport,
  CurrentSave,
  SaveSource,
  SavesAnswer,
  SelfInstallDone,
  SelfInstallTarget,
  SavedLogs,
  SentReport,
  SetupCheck,
  StartCheck,
  TeamMessage,
  TexturesAhead,
  CardTextures,
  UpdateInfo,
  Values,
  WrittenBack,
} from './types'
import { messageOf } from '../util'

export type InvokeFn = <T>(command: string, args?: Record<string, unknown>) => Promise<T>

/** A command that failed: Tauri rejects with the string the Rust side returned. */
export class BackendError extends Error {
  readonly command: string

  constructor(command: string, message: string) {
    super(message)
    this.name = 'BackendError'
    this.command = command
  }
}

/** The commands registered in `generate_handler!` (src-tauri/src/main.rs). */
export const COMMAND_NAMES: readonly string[] = [
  'bootstrap',
  'find_game',
  'game_near',
  'clear_shader_cache',
  'native_engine',
  'textures_ahead',
  'card_textures',
  'clear_card_textures',
  'start_textures',
  'pause_textures',
  'delete_textures',
  'hardware_info',
  'launcher_stats',
  'prepare_status',
  'check_path',
  'save_config',
  'load_settings',
  'save_settings',
  'start_check',
  'quit_apps',
  'fetch_metal',
  'metal_image',
  'take_metal',
  'start_process',
  'stop_process',
  'benchmark_history',
  'start_benchmark',
  'stop_benchmark',
  'save_benchmark_report',
  'save_benchmark_frames',
  'copy_info',
  'save_logs',
  'prepare_report',
  'send_report',
  'save_report',
  'my_reports',
  'my_reports_seen',
  'reports_blocked',
  'write_back',
  'check_game_files',
  'cancel_game_files_check',
  'runtime_status',
  'install_runtimes',
  'import_runtime',
  'remove_runtime',
  'mods_status',
  'install_mod',
  'mod_changes',
  'forget_mod_changes',
  'remove_mod',
  'look_at_mod',
  'import_mod',
  'adopt_mod',
  'open_mod_page',
  'check_mod_release',
  'game_displays',
  'players_now',
  'playtime_seconds',
  'reset_playtime',
  'switch_mods',
  'mod_sources',
  'add_mod_source',
  'remove_mod_source',
  'mod_source_offers',
  'fetch_source_mod',
  'forget_source_mod',
  'open_source_mod_page',
  'save_mod_order',
  'back_to_good_mods',
  'mods_failure_seen',
  'mod_settings',
  'save_mod_settings',
  'undo_mod_change',
  'mod_version_back',
  'clear_mod_history',
  'mod_profile',
  'check_update',
  'team_message',
  'open_message_link',
  'install_update',
  'look_at_zip',
  'install_zip',
  'older_versions',
  'fetch_older',
  'open_logs',
  'open_link',
  'create_shortcuts',
  'self_install_target',
  'self_install',
  'finish_self_install',
  'pc_checks',
  'pc_fix',
  'cancel_pc_fix',
  'ditto_found',
  'fg_tools',
  'recommend',
  'find_saves',
  'current_save',
  'import_saves',
  'usable_save_folder',
  'window_is_foreground',
]

export interface Commands {
  bootstrap(): Promise<Bootstrap>
  findGame(config: Config): Promise<Paths | null>
  /** The folder with the whole game near `folder`, which does not hold it; null when it does, or none is near. */
  gameNear(config: Config, folder: string): Promise<string | null>
  startCheck(config: Config, state: PrepareState): Promise<StartCheck>
  /** Asks these programs to quit, and waits some seconds: the names of those that are still there. */
  quitApps(pids: number[]): Promise<string[]>
  /** Fetches Apple's D3DMetal and sets up what it runs with: refused where that fails. */
  fetchMetal(config: Config): Promise<void>
  /** Apple's image with D3DMetal in it, once all of it is among a Mac player's downloads; else null. */
  metalImage(): Promise<string | null>
  /** Takes D3DMetal out of Apple's image: refused with the reason. */
  takeMetal(config: Config, image: string): Promise<void>
  startProcess(config: Config, kind: ProcessKind, diagnostic: boolean): Promise<void>
  stopProcess(): Promise<void>
  benchmarkHistory(): Promise<BenchmarkOverview>
  startBenchmark(config: Config, request: BenchmarkRequest): Promise<void>
  stopBenchmark(): Promise<void>
  saveBenchmarkReport(png: number[]): Promise<boolean>
  /** Saves a finished run's frame times for a PortWatch report; false where the player closed the dialog. */
  saveBenchmarkFrames(id: string): Promise<boolean>
  pcChecks(config: Config, consoleProfile: string, texture: string): Promise<SetupCheck[]>
  pcFix(config: Config, id: string): Promise<string>
  /** Stops the fix under way, when it is one that shows its progress (`onPcFixProgress`). */
  cancelPcFix(): Promise<void>
  loadSettings(dataDir: string): Promise<Values>
  saveSettings(dataDir: string, changes: Values): Promise<Values>
  saveConfig(config: Config): Promise<void>
  checkPath(key: string, path: string): Promise<void>
  checkUpdate(): Promise<UpdateInfo>
  /** The team's message to show now, or null: none, not for this version, or a file that is not as it should be. */
  teamMessage(): Promise<TeamMessage | null>
  /** Opens a message's page: only Mandy's Discord, site, forge and GitHub, checked again by the backend. */
  openMessageLink(url: string): Promise<void>
  /** The launcher starts again, or goes on with `installed` in the answer (Linux). */
  installUpdate(leonidaExe: string): Promise<UpdateInfo>
  /** What a zip the player gave is; nothing is installed. */
  lookAtZip(path: string): Promise<GivenZip>
  /** Installs the zip looked at last. The launcher starts again (null), or goes on with this leonida.exe (Linux). */
  installZip(path: string, leonidaExe: string): Promise<string | null>
  /** The versions the player can go back to, newest first: those a site still has. */
  olderVersions(): Promise<OlderVersion[]>
  /** Downloads one of them and says what it is; nothing is installed. */
  fetchOlder(version: string): Promise<GivenZip>
  checkGameFiles(config: Config): Promise<GameFilesCheck>
  cancelGameFilesCheck(): Promise<void>
  hardwareInfo(): Promise<Hardware>
  launcherStats(): Promise<LauncherStats>
  runtimeStatus(leonidaExe: string): Promise<Package[]>
  /** `id` null installs every package. */
  installRuntimes(leonidaExe: string, id: string | null): Promise<Package[]>
  importRuntime(leonidaExe: string, id: string, files: string[]): Promise<Package[]>
  /** Removes a package installed only on request (NVIDIA's DLSS 5 DLL): its files, and its folder when left empty. */
  removeRuntime(leonidaExe: string, id: string): Promise<Package[]>
  /** The catalogue's mods and their state in the mods folder of this leonida.exe. */
  modsStatus(leonidaExe: string): Promise<ModsReport>
  /** Installs, updates or repairs a mod: its files are downloaded now and checked against the catalogue. */
  installMod(leonidaExe: string, id: string, digest: string | null): Promise<ModsOutcome>
  /** Downloads and checks mod `id`, and says what installing it changes; `installMod` with its digest then does that. */
  modChanges(leonidaExe: string, id: string): Promise<ModChanges>
  /** The player said no to it: what was downloaded is let go of. */
  forgetModChanges(): Promise<void>
  /** Removes the files the launcher wrote for a mod. */
  removeMod(leonidaExe: string, id: string): Promise<ModsOutcome>
  /** What a mod the player brings is (a file, a folder or a zip), or why it cannot be imported; nothing is written. */
  lookAtMod(leonidaExe: string, paths: string[]): Promise<ModAnswer>
  /** Puts the mod looked at last in the mods folder, if it is still what was shown under `digest`. */
  importMod(leonidaExe: string, digest: string): Promise<ModsOutcome>
  /** Hands a mod the player put in the folder by hand to the launcher (its `.dll` or `.asi` files). */
  adoptMod(leonidaExe: string, files: string[]): Promise<ModsOutcome>
  /** Opens the mod's official repository in the browser. */
  openModPage(id: string): Promise<void>
  /** The tag of the latest release in a mod's repository: only that repository's host is asked. */
  checkModRelease(leonidaExe: string, id: string): Promise<ModRelease>
  gameDisplays(): Promise<GameDisplay[]>
  /** Seconds played in the games started from here; null when they cannot be read. */
  /** How many people are in game now; null when the relay did not say, or the player does not count their games. */
  playersNow(): Promise<number | null>
  playtimeSeconds(): Promise<number | null>
  resetPlaytime(): Promise<void>
  /** Turns mods of the folder on or off, all of them or none. */
  switchMods(leonidaExe: string, files: string[], on: boolean): Promise<ModsOutcome>
  /** The sources of mods the player added; nobody is asked. */
  modSources(): Promise<ModSource[]>
  /** Adds the source at the address the player typed, once it was read; gives its address in the list. */
  addModSource(address: string): Promise<string>
  removeModSource(url: string): Promise<ModSource[]>
  /** What a source offers; `again`: asked anew, not as it was read last. */
  modSourceOffers(url: string, again: boolean): Promise<ModOffer[]>
  /** Downloads the file of a mod a source offers, for `lookAtMod`; gives where it is. */
  fetchSourceMod(url: string, id: string): Promise<string>
  /** That file is not needed any more. */
  forgetSourceMod(): Promise<void>
  openSourceModPage(url: string, id: string): Promise<void>
  /** Makes `names` the order the game loads the mods folder's files in; null: by name again. */
  saveModOrder(leonidaExe: string, names: string[] | null): Promise<ModsOutcome>
  /** Turns on the mods of the last game that ended well, and the others off. */
  backToGoodMods(leonidaExe: string): Promise<ModsOutcome>
  /** The player answered what is offered after a game that ended with an error while mods were on. */
  modsFailureSeen(leonidaExe: string): Promise<void>
  /** The settings of the mod the game loads by `files`, from its own .ini files. */
  modSettings(leonidaExe: string, files: string[]): Promise<ModSheet[]>
  /** Writes `changes` into one of them, while it is still the one that was read. */
  saveModSettings(
    leonidaExe: string,
    files: string[],
    sheet: Pick<ModSheet, 'path' | 'sha256'>,
    changes: ModSetting[],
  ): Promise<ModsOutcome>
  /** Takes the last change of the mods folder back. */
  undoModChange(leonidaExe: string): Promise<ModsOutcome>
  /** Puts the version of a mod from before its last update back. */
  modVersionBack(leonidaExe: string, id: string): Promise<ModsOutcome>
  /** Empties what is kept for those two; the mods stay. */
  clearModHistory(leonidaExe: string): Promise<ModsOutcome>
  /** `active`: the profile the page shows as the active one (an action on an old list does nothing). */
  modProfile(leonidaExe: string, action: ModProfileAction, active: string): Promise<ModsOutcome>
  findSaves(dataDir: string, gameDir: string | null, extra: string | null): Promise<SaveSource[]>
  /** Mandy's own story save, the one in use: its slot count, date and title. */
  currentSave(dataDir: string): Promise<CurrentSave>
  importSaves(source: string, dataDir: string): Promise<SavesAnswer>
  /** The data folder that holds `savesDir`, once checked that Mandy can use it instead of `dataDir`; changes nothing. */
  usableSaveFolder(savesDir: string, dataDir: string): Promise<SavesAnswer>
  /** With `native`, only what the native engine made there. */
  clearShaderCache(config: Config, native?: boolean): Promise<number>
  nativeEngine(config: Config): Promise<NativeEngine>
  texturesAhead(config: Config): Promise<TexturesAhead>
  /** Begins to make the large textures ready, or `all`, or goes on (`onTexturesAhead` says how far). */
  startTextures(config: Config, all: boolean): Promise<void>
  pauseTextures(): Promise<void>
  /** Deletes what was made; resolves with the bytes freed. */
  deleteTextures(config: Config): Promise<number>
  /** The cache of textures for the card: its folder and size. */
  cardTextures(config: Config): Promise<CardTextures>
  /** Deletes that cache, and says how many bytes it was. */
  clearCardTextures(config: Config): Promise<number>
  copyInfo(config: Config, diagnostic: boolean): Promise<string>
  saveLogs(config: Config, diagnostic: boolean): Promise<SavedLogs>
  /** Makes the report to show, on the last run's crash or on nothing in particular; nothing is sent. */
  prepareReport(config: Config, diagnostic: boolean, crash: boolean): Promise<BugReport>
  /** Sends the report last made, with what the player wrote. */
  sendReport(said: string): Promise<SentReport>
  /** Writes it in the logs folder and shows it in Explorer; resolves with the file. */
  saveReport(said: string): Promise<string>
  /** The reports this player sent, the newest first; with `ask`, where the team is with them now. */
  myReports(ask: boolean): Promise<MyReport[]>
  /** The team takes no more reports from this player: its words, empty for none of its own; null where they may send. */
  reportsBlocked(): Promise<string | null>
  /** The player looked at them: none has news any more. */
  myReportsSeen(): Promise<void>
  /** Adds the player's words to report `number`, under the team's last `answer` as they read it; `log`: with the report last made. */
  writeBack(number: number, answer: string, said: string, log: boolean): Promise<WrittenBack>
  openLogs(): Promise<void>
  openLink(name: string): Promise<void>
  /**
   * Makes Mandy.lnk on the Desktop and in the Start menu, to the launcher's exe where it is now (the same names are
   * replaced); resolves with the two shortcut files.
   */
  createShortcuts(): Promise<string[]>
  /** The folder an install in `dir` really goes in (`<dir>\\Mandy`) and its drive's free space, or why not there. */
  selfInstallTarget(dir: string): Promise<SelfInstallTarget>
  /** Installs Mandy in `dir`, starts the installed launcher and quits (progress: `selfinstall-progress`). */
  selfInstall(dir: string): Promise<void>
  /** The start after an install removes what it was installed from; null when this start is not that one. */
  finishSelfInstall(): Promise<SelfInstallDone | null>
  /** Whether DittoSR's file is there (`dittosr\\` beside leonida.exe): no package brings it. */
  dittoFound(config: Config): Promise<boolean>
  fgTools(config: Config): Promise<FgTools | null>
  recommend(config: Config, action: 'read' | 'apply' | 'decline'): Promise<RecommendReport | null>
  prepareStatus(config: Config): Promise<PrepareStatus>
  /**
   * Whether the launcher's window, or a window it owns (a file dialog), is the foreground window, as Windows says it: the
   * starting focus of the motion budget. Rejects where it cannot be told (not Windows).
   */
  windowIsForeground(): Promise<boolean>
}

export function createCommands(invoke: InvokeFn): Commands {
  const call = async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
    try {
      return await invoke<T>(command, args)
    } catch (error) {
      throw new BackendError(command, messageOf(error))
    }
  }

  return {
    bootstrap: () => call('bootstrap'),
    findGame: (config) => call('find_game', { config }),
    gameNear: (config, folder) => call('game_near', { config, folder }),
    windowIsForeground: () => call('window_is_foreground'),
    startCheck: (config, state) => call('start_check', { config, state }),
    quitApps: (pids) => call('quit_apps', { pids }),
    fetchMetal: (config) => call('fetch_metal', { config }),
    metalImage: () => call('metal_image'),
    takeMetal: (config, image) => call('take_metal', { config, image }),
    startProcess: (config, kind, diagnostic) => call('start_process', { config, kind, changes: {}, diagnostic }),
    stopProcess: () => call('stop_process'),
    benchmarkHistory: () => call('benchmark_history'),
    startBenchmark: (config, request) => call('start_benchmark', { config, request }),
    stopBenchmark: () => call('stop_benchmark'),
    saveBenchmarkReport: (png) => call('save_benchmark_report', { png }),
    saveBenchmarkFrames: (id) => call('save_benchmark_frames', { id }),
    pcChecks: (config, consoleProfile, texture) => call('pc_checks', { config, console: consoleProfile, texture }),
    pcFix: (config, id) => call('pc_fix', { config, id }),
    cancelPcFix: () => call('cancel_pc_fix'),
    loadSettings: (dataDir) => call('load_settings', { dataDir }),
    saveSettings: (dataDir, changes) => call('save_settings', { dataDir, changes }),
    saveConfig: (config) => call('save_config', { config }),
    checkPath: (key, path) => call('check_path', { key, path }),
    checkUpdate: () => call('check_update'),
    teamMessage: () => call('team_message'),
    openMessageLink: (url) => call('open_message_link', { url }),
    installUpdate: (leonidaExe) => call('install_update', { leonidaExe }),
    lookAtZip: (path) => call('look_at_zip', { path }),
    installZip: (path, leonidaExe) => call('install_zip', { path, leonidaExe }),
    olderVersions: () => call('older_versions'),
    fetchOlder: (version) => call('fetch_older', { version }),
    checkGameFiles: (config) => call('check_game_files', { config }),
    cancelGameFilesCheck: () => call('cancel_game_files_check'),
    hardwareInfo: () => call('hardware_info'),
    launcherStats: () => call('launcher_stats'),
    runtimeStatus: (leonidaExe) => call('runtime_status', { leonidaExe }),
    installRuntimes: (leonidaExe, id) => call('install_runtimes', { leonidaExe, id }),
    importRuntime: (leonidaExe, id, files) => call('import_runtime', { leonidaExe, id, files }),
    removeRuntime: (leonidaExe, id) => call('remove_runtime', { leonidaExe, id }),
    modsStatus: (leonidaExe) => call('mods_status', { leonidaExe }),
    installMod: (leonidaExe, id, digest) => call('install_mod', { leonidaExe, id, digest }),
    modChanges: (leonidaExe, id) => call('mod_changes', { leonidaExe, id }),
    forgetModChanges: () => call('forget_mod_changes'),
    removeMod: (leonidaExe, id) => call('remove_mod', { leonidaExe, id }),
    lookAtMod: (leonidaExe, paths) => call('look_at_mod', { leonidaExe, paths }),
    importMod: (leonidaExe, digest) => call('import_mod', { leonidaExe, digest }),
    adoptMod: (leonidaExe, files) => call('adopt_mod', { leonidaExe, files }),
    openModPage: (id) => call('open_mod_page', { id }),
    checkModRelease: (leonidaExe, id) => call('check_mod_release', { leonidaExe, id }),
    gameDisplays: () => call('game_displays'),
    playersNow: () => call('players_now'),
    playtimeSeconds: () => call('playtime_seconds'),
    resetPlaytime: () => call('reset_playtime'),
    switchMods: (leonidaExe, files, on) => call('switch_mods', { leonidaExe, files, on }),
    modSources: () => call('mod_sources'),
    addModSource: (address) => call('add_mod_source', { address }),
    removeModSource: (url) => call('remove_mod_source', { url }),
    modSourceOffers: (url, again) => call('mod_source_offers', { url, again }),
    fetchSourceMod: (url, id) => call('fetch_source_mod', { url, id }),
    forgetSourceMod: () => call('forget_source_mod'),
    openSourceModPage: (url, id) => call('open_source_mod_page', { url, id }),
    saveModOrder: (leonidaExe, names) => call('save_mod_order', { leonidaExe, names }),
    backToGoodMods: (leonidaExe) => call('back_to_good_mods', { leonidaExe }),
    modsFailureSeen: (leonidaExe) => call('mods_failure_seen', { leonidaExe }),
    modSettings: (leonidaExe, files) => call('mod_settings', { leonidaExe, files }),
    saveModSettings: (leonidaExe, files, { path, sha256 }, changes) =>
      call('save_mod_settings', { leonidaExe, files, path, sha256, changes }),
    undoModChange: (leonidaExe) => call('undo_mod_change', { leonidaExe }),
    modVersionBack: (leonidaExe, id) => call('mod_version_back', { leonidaExe, id }),
    clearModHistory: (leonidaExe) => call('clear_mod_history', { leonidaExe }),
    modProfile: (leonidaExe, action, active) => call('mod_profile', { leonidaExe, action, active }),
    findSaves: (dataDir, gameDir, extra) => call('find_saves', { dataDir, gameDir, extra }),
    currentSave: (dataDir) => call('current_save', { dataDir }),
    importSaves: (source, dataDir) => call('import_saves', { source, dataDir }),
    usableSaveFolder: (savesDir, dataDir) => call('usable_save_folder', { savesDir, dataDir }),
    clearShaderCache: (config, native = false) => call('clear_shader_cache', { config, native }),
    nativeEngine: (config) => call('native_engine', { config }),
    texturesAhead: (config) => call('textures_ahead', { config }),
    startTextures: (config, all) => call('start_textures', { config, all }),
    pauseTextures: () => call('pause_textures'),
    deleteTextures: (config) => call('delete_textures', { config }),
    cardTextures: (config) => call('card_textures', { config }),
    clearCardTextures: (config) => call('clear_card_textures', { config }),
    copyInfo: (config, diagnostic) => call('copy_info', { config, diagnostic }),
    saveLogs: (config, diagnostic) => call('save_logs', { config, diagnostic }),
    prepareReport: (config, diagnostic, crash) => call('prepare_report', { config, diagnostic, crash }),
    sendReport: (said) => call('send_report', { said }),
    saveReport: (said) => call('save_report', { said }),
    myReports: (ask) => call('my_reports', { ask }),
    reportsBlocked: () => call('reports_blocked'),
    myReportsSeen: () => call('my_reports_seen'),
    writeBack: (number, answer, said, log) => call('write_back', { number, answer, said, log }),
    openLogs: () => call('open_logs'),
    openLink: (name) => call('open_link', { name }),
    createShortcuts: () => call('create_shortcuts'),
    selfInstallTarget: (dir) => call('self_install_target', { dir }),
    selfInstall: (dir) => call('self_install', { dir }),
    finishSelfInstall: () => call('finish_self_install'),
    dittoFound: (config) => call('ditto_found', { config }),
    fgTools: (config) => call('fg_tools', { config }),
    recommend: (config, action) => call('recommend', { config, action }),
    prepareStatus: (config) => call('prepare_status', { config }),
  }
}
