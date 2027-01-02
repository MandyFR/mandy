import { describe, expect, test } from 'vitest'
import { BackendError, COMMAND_NAMES, createCommands, type Commands, type InvokeFn } from './commands'
import type { BenchmarkRequest, Config, ProcessKind } from './types'

const config = { language: 'en' } as unknown as Config
const kind: ProcessKind = 'play'
const request: BenchmarkRequest = {
  track: 'jason-house',
  repeats: 1,
  warmup: false,
  uncapped: true,
  note: '',
  variants: [],
}

type Call = [command: string, args: Record<string, unknown> | undefined]

interface Row {
  method: keyof Commands
  run: (c: Commands) => Promise<unknown>
  command: string
  args: Record<string, unknown> | undefined
}

const rows: Row[] = [
  { method: 'findGame', run: (c) => c.findGame(config), command: 'find_game', args: { config } },
  {
    method: 'gameNear',
    run: (c) => c.gameNear(config, 'D:/Games'),
    command: 'game_near',
    args: { config, folder: 'D:/Games' },
  },
  { method: 'bootstrap', run: (c) => c.bootstrap(), command: 'bootstrap', args: undefined },
  {
    method: 'startCheck',
    run: (c) => c.startCheck(config, 'not_prepared'),
    command: 'start_check',
    args: { config, state: 'not_prepared' },
  },
  { method: 'quitApps', run: (c) => c.quitApps([7, 8]), command: 'quit_apps', args: { pids: [7, 8] } },
  { method: 'fetchMetal', run: (c) => c.fetchMetal(config), command: 'fetch_metal', args: { config } },
  { method: 'metalImage', run: (c) => c.metalImage(), command: 'metal_image', args: undefined },
  {
    method: 'takeMetal',
    run: (c) => c.takeMetal(config, '/Downloads/toolkit.dmg'),
    command: 'take_metal',
    args: { config, image: '/Downloads/toolkit.dmg' },
  },
  {
    method: 'startProcess',
    run: (c) => c.startProcess(config, kind, true),
    command: 'start_process',
    args: { config, kind: 'play', changes: {}, diagnostic: true },
  },
  { method: 'stopProcess', run: (c) => c.stopProcess(), command: 'stop_process', args: undefined },
  { method: 'benchmarkHistory', run: (c) => c.benchmarkHistory(), command: 'benchmark_history', args: undefined },
  {
    method: 'startBenchmark',
    run: (c) => c.startBenchmark(config, request),
    command: 'start_benchmark',
    args: { config, request },
  },
  { method: 'stopBenchmark', run: (c) => c.stopBenchmark(), command: 'stop_benchmark', args: undefined },
  {
    method: 'saveBenchmarkReport',
    run: (c) => c.saveBenchmarkReport([137, 80]),
    command: 'save_benchmark_report',
    args: { png: [137, 80] },
  },
  {
    method: 'saveBenchmarkFrames',
    run: (c) => c.saveBenchmarkFrames('run-1'),
    command: 'save_benchmark_frames',
    args: { id: 'run-1' },
  },
  {
    method: 'windowIsForeground',
    run: (c) => c.windowIsForeground(),
    command: 'window_is_foreground',
    args: undefined,
  },
  {
    method: 'pcChecks',
    run: (c) => c.pcChecks(config, 'Console', 'High'),
    command: 'pc_checks',
    args: { config, console: 'Console', texture: 'High' },
  },
  { method: 'pcFix', run: (c) => c.pcFix(config, 'vram'), command: 'pc_fix', args: { config, id: 'vram' } },
  { method: 'cancelPcFix', run: (c) => c.cancelPcFix(), command: 'cancel_pc_fix', args: undefined },
  {
    method: 'loadSettings',
    run: (c) => c.loadSettings('data'),
    command: 'load_settings',
    args: { dataDir: 'data' },
  },
  {
    method: 'saveSettings',
    run: (c) => c.saveSettings('data', { a: 'b' }),
    command: 'save_settings',
    args: { dataDir: 'data', changes: { a: 'b' } },
  },
  { method: 'saveConfig', run: (c) => c.saveConfig(config), command: 'save_config', args: { config } },
  {
    method: 'checkPath',
    run: (c) => c.checkPath('gameDir', 'x'),
    command: 'check_path',
    args: { key: 'gameDir', path: 'x' },
  },
  { method: 'checkUpdate', run: (c) => c.checkUpdate(), command: 'check_update', args: undefined },
  { method: 'teamMessage', run: (c) => c.teamMessage(), command: 'team_message', args: undefined },
  {
    method: 'openMessageLink',
    run: (c) => c.openMessageLink('sample-link'),
    command: 'open_message_link',
    args: { url: 'sample-link' },
  },
  {
    method: 'installUpdate',
    run: (c) => c.installUpdate('exe'),
    command: 'install_update',
    args: { leonidaExe: 'exe' },
  },
  { method: 'lookAtZip', run: (c) => c.lookAtZip('a.zip'), command: 'look_at_zip', args: { path: 'a.zip' } },
  {
    method: 'installZip',
    run: (c) => c.installZip('a.zip', 'exe'),
    command: 'install_zip',
    args: { path: 'a.zip', leonidaExe: 'exe' },
  },
  { method: 'olderVersions', run: (c) => c.olderVersions(), command: 'older_versions', args: undefined },
  { method: 'fetchOlder', run: (c) => c.fetchOlder('2.2.0'), command: 'fetch_older', args: { version: '2.2.0' } },
  {
    method: 'checkGameFiles',
    run: (c) => c.checkGameFiles(config),
    command: 'check_game_files',
    args: { config },
  },
  {
    method: 'cancelGameFilesCheck',
    run: (c) => c.cancelGameFilesCheck(),
    command: 'cancel_game_files_check',
    args: undefined,
  },
  { method: 'hardwareInfo', run: (c) => c.hardwareInfo(), command: 'hardware_info', args: undefined },
  { method: 'launcherStats', run: (c) => c.launcherStats(), command: 'launcher_stats', args: undefined },
  {
    method: 'runtimeStatus',
    run: (c) => c.runtimeStatus('exe'),
    command: 'runtime_status',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'installRuntimes',
    run: (c) => c.installRuntimes('exe', null),
    command: 'install_runtimes',
    args: { leonidaExe: 'exe', id: null },
  },
  {
    method: 'importRuntime',
    run: (c) => c.importRuntime('exe', 'dlss', ['a.zip']),
    command: 'import_runtime',
    args: { leonidaExe: 'exe', id: 'dlss', files: ['a.zip'] },
  },
  {
    method: 'removeRuntime',
    run: (c) => c.removeRuntime('exe', 'dlss-nr'),
    command: 'remove_runtime',
    args: { leonidaExe: 'exe', id: 'dlss-nr' },
  },
  {
    method: 'modsStatus',
    run: (c) => c.modsStatus('exe'),
    command: 'mods_status',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'installMod',
    run: (c) => c.installMod('exe', 'vicehook', 'abc'),
    command: 'install_mod',
    args: { leonidaExe: 'exe', id: 'vicehook', digest: 'abc' },
  },
  {
    method: 'modChanges',
    run: (c) => c.modChanges('exe', 'vicehook'),
    command: 'mod_changes',
    args: { leonidaExe: 'exe', id: 'vicehook' },
  },
  { method: 'forgetModChanges', run: (c) => c.forgetModChanges(), command: 'forget_mod_changes', args: undefined },
  {
    method: 'removeMod',
    run: (c) => c.removeMod('exe', 'vicehook'),
    command: 'remove_mod',
    args: { leonidaExe: 'exe', id: 'vicehook' },
  },
  { method: 'playersNow', run: (c) => c.playersNow(), command: 'players_now', args: undefined },
  { method: 'playtimeSeconds', run: (c) => c.playtimeSeconds(), command: 'playtime_seconds', args: undefined },
  { method: 'resetPlaytime', run: (c) => c.resetPlaytime(), command: 'reset_playtime', args: undefined },
  { method: 'gameDisplays', run: (c) => c.gameDisplays(), command: 'game_displays', args: undefined },
  {
    method: 'lookAtMod',
    run: (c) => c.lookAtMod('exe', ['a.zip']),
    command: 'look_at_mod',
    args: { leonidaExe: 'exe', paths: ['a.zip'] },
  },
  {
    method: 'importMod',
    run: (c) => c.importMod('exe', 'abc'),
    command: 'import_mod',
    args: { leonidaExe: 'exe', digest: 'abc' },
  },
  {
    method: 'adoptMod',
    run: (c) => c.adoptMod('exe', ['a.dll']),
    command: 'adopt_mod',
    args: { leonidaExe: 'exe', files: ['a.dll'] },
  },
  {
    method: 'switchMods',
    run: (c) => c.switchMods('exe', ['a.dll'], false),
    command: 'switch_mods',
    args: { leonidaExe: 'exe', files: ['a.dll'], on: false },
  },
  { method: 'modSources', run: (c) => c.modSources(), command: 'mod_sources', args: undefined },
  {
    method: 'addModSource',
    run: (c) => c.addModSource('example.com'),
    command: 'add_mod_source',
    args: { address: 'example.com' },
  },
  {
    method: 'removeModSource',
    run: (c) => c.removeModSource('u'),
    command: 'remove_mod_source',
    args: { url: 'u' },
  },
  {
    method: 'modSourceOffers',
    run: (c) => c.modSourceOffers('u', true),
    command: 'mod_source_offers',
    args: { url: 'u', again: true },
  },
  {
    method: 'fetchSourceMod',
    run: (c) => c.fetchSourceMod('u', 'a'),
    command: 'fetch_source_mod',
    args: { url: 'u', id: 'a' },
  },
  { method: 'forgetSourceMod', run: (c) => c.forgetSourceMod(), command: 'forget_source_mod', args: undefined },
  {
    method: 'openSourceModPage',
    run: (c) => c.openSourceModPage('u', 'a'),
    command: 'open_source_mod_page',
    args: { url: 'u', id: 'a' },
  },
  {
    method: 'saveModOrder',
    run: (c) => c.saveModOrder('exe', ['b.dll', 'a.dll']),
    command: 'save_mod_order',
    args: { leonidaExe: 'exe', names: ['b.dll', 'a.dll'] },
  },
  {
    method: 'backToGoodMods',
    run: (c) => c.backToGoodMods('exe'),
    command: 'back_to_good_mods',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'modsFailureSeen',
    run: (c) => c.modsFailureSeen('exe'),
    command: 'mods_failure_seen',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'modSettings',
    run: (c) => c.modSettings('exe', ['a.dll']),
    command: 'mod_settings',
    args: { leonidaExe: 'exe', files: ['a.dll'] },
  },
  {
    method: 'saveModSettings',
    run: (c) => c.saveModSettings('exe', ['a.dll'], { path: 'a.ini', sha256: 'abc' }, []),
    command: 'save_mod_settings',
    args: { leonidaExe: 'exe', files: ['a.dll'], path: 'a.ini', sha256: 'abc', changes: [] },
  },
  {
    method: 'undoModChange',
    run: (c) => c.undoModChange('exe'),
    command: 'undo_mod_change',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'modVersionBack',
    run: (c) => c.modVersionBack('exe', 'a-mod'),
    command: 'mod_version_back',
    args: { leonidaExe: 'exe', id: 'a-mod' },
  },
  {
    method: 'clearModHistory',
    run: (c) => c.clearModHistory('exe'),
    command: 'clear_mod_history',
    args: { leonidaExe: 'exe' },
  },
  {
    method: 'modProfile',
    run: (c) => c.modProfile('exe', { kind: 'select', name: 'Photos' }, 'Default'),
    command: 'mod_profile',
    args: { leonidaExe: 'exe', action: { kind: 'select', name: 'Photos' }, active: 'Default' },
  },
  {
    method: 'checkModRelease',
    run: (c) => c.checkModRelease('exe', 'a-mod'),
    command: 'check_mod_release',
    args: { leonidaExe: 'exe', id: 'a-mod' },
  },
  { method: 'openModPage', run: (c) => c.openModPage('vicehook'), command: 'open_mod_page', args: { id: 'vicehook' } },
  {
    method: 'findSaves',
    run: (c) => c.findSaves('data', 'game', 'extra'),
    command: 'find_saves',
    args: { dataDir: 'data', gameDir: 'game', extra: 'extra' },
  },
  {
    method: 'currentSave',
    run: (c) => c.currentSave('data'),
    command: 'current_save',
    args: { dataDir: 'data' },
  },
  {
    method: 'importSaves',
    run: (c) => c.importSaves('src', 'data'),
    command: 'import_saves',
    args: { source: 'src', dataDir: 'data' },
  },
  {
    method: 'usableSaveFolder',
    run: (c) => c.usableSaveFolder('saves', 'data'),
    command: 'usable_save_folder',
    args: { savesDir: 'saves', dataDir: 'data' },
  },
  {
    method: 'clearShaderCache',
    run: (c) => c.clearShaderCache(config),
    command: 'clear_shader_cache',
    args: { config, native: false },
  },
  {
    method: 'nativeEngine',
    run: (c) => c.nativeEngine(config),
    command: 'native_engine',
    args: { config },
  },
  { method: 'texturesAhead', run: (c) => c.texturesAhead(config), command: 'textures_ahead', args: { config } },
  {
    method: 'startTextures',
    run: (c) => c.startTextures(config, true),
    command: 'start_textures',
    args: { config, all: true },
  },
  { method: 'pauseTextures', run: (c) => c.pauseTextures(), command: 'pause_textures', args: undefined },
  { method: 'deleteTextures', run: (c) => c.deleteTextures(config), command: 'delete_textures', args: { config } },
  { method: 'cardTextures', run: (c) => c.cardTextures(config), command: 'card_textures', args: { config } },
  {
    method: 'clearCardTextures',
    run: (c) => c.clearCardTextures(config),
    command: 'clear_card_textures',
    args: { config },
  },
  {
    method: 'copyInfo',
    run: (c) => c.copyInfo(config, false),
    command: 'copy_info',
    args: { config, diagnostic: false },
  },
  {
    method: 'saveLogs',
    run: (c) => c.saveLogs(config, true),
    command: 'save_logs',
    args: { config, diagnostic: true },
  },
  {
    method: 'prepareReport',
    run: (c) => c.prepareReport(config, false, true),
    command: 'prepare_report',
    args: { config, diagnostic: false, crash: true },
  },
  {
    method: 'sendReport',
    run: (c) => c.sendReport('driving'),
    command: 'send_report',
    args: { said: 'driving' },
  },
  {
    method: 'saveReport',
    run: (c) => c.saveReport('driving'),
    command: 'save_report',
    args: { said: 'driving' },
  },
  { method: 'myReports', run: (c) => c.myReports(true), command: 'my_reports', args: { ask: true } },
  { method: 'reportsBlocked', run: (c) => c.reportsBlocked(), command: 'reports_blocked', args: undefined },
  { method: 'myReportsSeen', run: (c) => c.myReportsSeen(), command: 'my_reports_seen', args: undefined },
  {
    method: 'writeBack',
    run: (c) => c.writeBack(16, 'Which card?', 'yes', true),
    command: 'write_back',
    args: { number: 16, answer: 'Which card?', said: 'yes', log: true },
  },
  { method: 'openLogs', run: (c) => c.openLogs(), command: 'open_logs', args: undefined },
  { method: 'openLink', run: (c) => c.openLink('site'), command: 'open_link', args: { name: 'site' } },
  { method: 'dittoFound', run: (c) => c.dittoFound(config), command: 'ditto_found', args: { config } },
  { method: 'fgTools', run: (c) => c.fgTools(config), command: 'fg_tools', args: { config } },
  {
    method: 'recommend',
    run: (c) => c.recommend(config, 'read'),
    command: 'recommend',
    args: { config, action: 'read' },
  },
  {
    method: 'createShortcuts',
    run: (c) => c.createShortcuts(),
    command: 'create_shortcuts',
    args: undefined,
  },
  {
    method: 'selfInstallTarget',
    run: (c) => c.selfInstallTarget('D:\\Games'),
    command: 'self_install_target',
    args: { dir: 'D:\\Games' },
  },
  {
    method: 'selfInstall',
    run: (c) => c.selfInstall('D:\\Games'),
    command: 'self_install',
    args: { dir: 'D:\\Games' },
  },
  { method: 'finishSelfInstall', run: (c) => c.finishSelfInstall(), command: 'finish_self_install', args: undefined },
  {
    method: 'prepareStatus',
    run: (c) => c.prepareStatus(config),
    command: 'prepare_status',
    args: { config },
  },
]

function recorder(): { invoke: InvokeFn; calls: Call[] } {
  const calls: Call[] = []
  const invoke: InvokeFn = <T>(command: string, args?: Record<string, unknown>) => {
    calls.push([command, args])
    return Promise.resolve(undefined as T)
  }
  return { invoke, calls }
}

describe('commands', () => {
  test('the table covers every command exactly once', () => {
    expect(rows.map((r) => r.command).sort()).toEqual([...COMMAND_NAMES].sort())
    expect(new Set(rows.map((r) => r.method)).size).toBe(rows.length)
    expect(COMMAND_NAMES).toHaveLength(101)
  })

  test.each(rows)('$method sends $command with the exact arguments', async (row) => {
    const { invoke, calls } = recorder()
    await row.run(createCommands(invoke))
    expect(calls).toHaveLength(1)
    const [command, args] = calls[0]!
    expect(command).toBe(row.command)
    expect(args).toEqual(row.args)
    if (row.args === undefined) expect(args).toBeUndefined()
  })

  test.each(rows)('$method rejects with a BackendError carrying the command and the message', async (row) => {
    const invoke: InvokeFn = () => Promise.reject('Unknown theme')
    const error = await row.run(createCommands(invoke)).then(
      () => null,
      (e: unknown) => e,
    )
    expect(error).toBeInstanceOf(BackendError)
    expect((error as BackendError).message).toBe('Unknown theme')
    expect((error as BackendError).command).toBe(row.command)
  })

  test('save_config names its command in the error', async () => {
    const invoke: InvokeFn = () => Promise.reject('Unknown theme')
    await expect(createCommands(invoke).saveConfig(config)).rejects.toMatchObject({
      message: 'Unknown theme',
      command: 'save_config',
    })
  })

  test('an Error rejection keeps its message', async () => {
    const invoke: InvokeFn = () => Promise.reject(new Error('boom'))
    await expect(createCommands(invoke).stopProcess()).rejects.toMatchObject({
      message: 'boom',
      command: 'stop_process',
    })
  })

  test('the resolved value is passed through', async () => {
    const invoke: InvokeFn = <T>() => Promise.resolve({ state: 'prepared' } as T)
    await expect(createCommands(invoke).prepareStatus(config)).resolves.toEqual({ state: 'prepared' })
  })
})
