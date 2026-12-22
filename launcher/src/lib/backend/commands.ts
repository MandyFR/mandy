import type {
  Bootstrap,
  BugReport,
  BenchmarkOverview,
  BenchmarkRequest,
  Config,
  FgTools,
  GameFilesCheck,
  Hardware,
  LauncherStats,
  ModsOutcome,
  ModsReport,
  Package,
  PrepareStatus,
  ProcessKind,
  RecommendReport,
  CurrentSave,
  SaveSource,
  SelfInstallDone,
  SelfInstallTarget,
  SavedLogs,
  SentReport,
  SetupCheck,
  TeamMessage,
  UpdateInfo,
  Values,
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
  'clear_shader_cache',
  'hardware_info',
  'launcher_stats',
  'prepare_status',
  'check_path',
  'save_config',
  'load_settings',
  'save_settings',
  'start_process',
  'stop_process',
  'benchmark_history',
  'start_benchmark',
  'stop_benchmark',
  'save_benchmark_report',
  'copy_info',
  'save_logs',
  'prepare_report',
  'send_report',
  'save_report',
  'check_game_files',
  'cancel_game_files_check',
  'runtime_status',
  'install_runtimes',
  'import_runtime',
  'remove_runtime',
  'mods_status',
  'install_mod',
  'remove_mod',
  'open_mod_page',
  'check_update',
  'team_message',
  'open_message_link',
  'install_update',
  'open_logs',
  'open_link',
  'create_shortcuts',
  'self_install_target',
  'self_install',
  'finish_self_install',
  'pc_checks',
  'pc_fix',
  'fg_tools',
  'recommend',
  'find_saves',
  'current_save',
  'import_saves',
  'window_is_foreground',
]

export interface Commands {
  bootstrap(): Promise<Bootstrap>
  startProcess(config: Config, kind: ProcessKind, diagnostic: boolean): Promise<void>
  stopProcess(): Promise<void>
  benchmarkHistory(): Promise<BenchmarkOverview>
  startBenchmark(config: Config, request: BenchmarkRequest): Promise<void>
  stopBenchmark(): Promise<void>
  saveBenchmarkReport(png: number[]): Promise<boolean>
  pcChecks(config: Config, consoleProfile: string, texture: string): Promise<SetupCheck[]>
  pcFix(config: Config, id: string): Promise<string>
  loadSettings(dataDir: string): Promise<Values>
  saveSettings(dataDir: string, changes: Values): Promise<Values>
  saveConfig(config: Config): Promise<void>
  checkPath(key: string, path: string): Promise<void>
  checkUpdate(): Promise<UpdateInfo>
  /** The team's message to show now, or null: none, not for this version, or a file that is not as it should be. */
  teamMessage(): Promise<TeamMessage | null>
  /** Opens a message's page: only Mandy's Discord and GitHub, checked again by the backend. */
  openMessageLink(url: string): Promise<void>
  installUpdate(leonidaExe: string): Promise<UpdateInfo>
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
  installMod(leonidaExe: string, id: string): Promise<ModsOutcome>
  /** Removes the files the launcher wrote for a mod. */
  removeMod(leonidaExe: string, id: string): Promise<ModsOutcome>
  /** Opens the mod's official repository in the browser. */
  openModPage(id: string): Promise<void>
  findSaves(dataDir: string, gameDir: string | null, extra: string | null): Promise<SaveSource[]>
  /** Mandy's own story save, the one in use: its slot count, date and title. */
  currentSave(dataDir: string): Promise<CurrentSave>
  importSaves(source: string, dataDir: string): Promise<string>
  clearShaderCache(config: Config): Promise<number>
  copyInfo(config: Config, diagnostic: boolean): Promise<string>
  saveLogs(config: Config, diagnostic: boolean): Promise<SavedLogs>
  /** Makes the report to show, on the last run's crash or on nothing in particular; nothing is sent. */
  prepareReport(config: Config, diagnostic: boolean, crash: boolean): Promise<BugReport>
  /** Sends the report last made, with what the player wrote. */
  sendReport(said: string, reply: string): Promise<SentReport>
  /** Writes it in the logs folder and shows it in Explorer; resolves with the file. */
  saveReport(said: string, reply: string): Promise<string>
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
    windowIsForeground: () => call('window_is_foreground'),
    startProcess: (config, kind, diagnostic) => call('start_process', { config, kind, changes: {}, diagnostic }),
    stopProcess: () => call('stop_process'),
    benchmarkHistory: () => call('benchmark_history'),
    startBenchmark: (config, request) => call('start_benchmark', { config, request }),
    stopBenchmark: () => call('stop_benchmark'),
    saveBenchmarkReport: (png) => call('save_benchmark_report', { png }),
    pcChecks: (config, consoleProfile, texture) => call('pc_checks', { config, console: consoleProfile, texture }),
    pcFix: (config, id) => call('pc_fix', { config, id }),
    loadSettings: (dataDir) => call('load_settings', { dataDir }),
    saveSettings: (dataDir, changes) => call('save_settings', { dataDir, changes }),
    saveConfig: (config) => call('save_config', { config }),
    checkPath: (key, path) => call('check_path', { key, path }),
    checkUpdate: () => call('check_update'),
    teamMessage: () => call('team_message'),
    openMessageLink: (url) => call('open_message_link', { url }),
    installUpdate: (leonidaExe) => call('install_update', { leonidaExe }),
    checkGameFiles: (config) => call('check_game_files', { config }),
    cancelGameFilesCheck: () => call('cancel_game_files_check'),
    hardwareInfo: () => call('hardware_info'),
    launcherStats: () => call('launcher_stats'),
    runtimeStatus: (leonidaExe) => call('runtime_status', { leonidaExe }),
    installRuntimes: (leonidaExe, id) => call('install_runtimes', { leonidaExe, id }),
    importRuntime: (leonidaExe, id, files) => call('import_runtime', { leonidaExe, id, files }),
    removeRuntime: (leonidaExe, id) => call('remove_runtime', { leonidaExe, id }),
    modsStatus: (leonidaExe) => call('mods_status', { leonidaExe }),
    installMod: (leonidaExe, id) => call('install_mod', { leonidaExe, id }),
    removeMod: (leonidaExe, id) => call('remove_mod', { leonidaExe, id }),
    openModPage: (id) => call('open_mod_page', { id }),
    findSaves: (dataDir, gameDir, extra) => call('find_saves', { dataDir, gameDir, extra }),
    currentSave: (dataDir) => call('current_save', { dataDir }),
    importSaves: (source, dataDir) => call('import_saves', { source, dataDir }),
    clearShaderCache: (config) => call('clear_shader_cache', { config }),
    copyInfo: (config, diagnostic) => call('copy_info', { config, diagnostic }),
    saveLogs: (config, diagnostic) => call('save_logs', { config, diagnostic }),
    prepareReport: (config, diagnostic, crash) => call('prepare_report', { config, diagnostic, crash }),
    sendReport: (said, reply) => call('send_report', { said, reply }),
    saveReport: (said, reply) => call('save_report', { said, reply }),
    openLogs: () => call('open_logs'),
    openLink: (name) => call('open_link', { name }),
    createShortcuts: () => call('create_shortcuts'),
    selfInstallTarget: (dir) => call('self_install_target', { dir }),
    selfInstall: (dir) => call('self_install', { dir }),
    finishSelfInstall: () => call('finish_self_install'),
    fgTools: (config) => call('fg_tools', { config }),
    recommend: (config, action) => call('recommend', { config, action }),
    prepareStatus: (config) => call('prepare_status', { config }),
  }
}
