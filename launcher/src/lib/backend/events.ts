import type {
  GameFilesProgress,
  LauncherStats,
  LogLine,
  ModProgress,
  ProcessStatus,
  RuntimeProgress,
  TexturesAhead,
  UpdateProgress,
} from './types'

export type ListenFn = <T>(event: string, handler: (payload: T) => void) => Promise<() => void>
export type Unlisten = () => void

export const EVENT_NAMES = [
  'process-status',
  'process-log',
  'gamefiles-progress',
  'runtime-progress',
  'mod-progress',
  'update-progress',
  'launcher-stats',
  'playtime-changed',
  'selfinstall-progress',
  'pcfix-progress',
  'textures-progress',
] as const

export interface Events {
  onProcessStatus(h: (s: ProcessStatus) => void): Promise<Unlisten>
  onProcessLog(h: (lines: LogLine[]) => void): Promise<Unlisten>
  onGameFilesProgress(h: (p: GameFilesProgress) => void): Promise<Unlisten>
  onRuntimeProgress(h: (p: RuntimeProgress) => void): Promise<Unlisten>
  onModProgress(h: (p: ModProgress) => void): Promise<Unlisten>
  onUpdateProgress(h: (p: UpdateProgress) => void): Promise<Unlisten>
  onLauncherStats(h: (s: LauncherStats) => void): Promise<Unlisten>
  /** The time played was written: every minute of a game, and at its end. */
  onPlaytimeChanged(h: () => void): Promise<Unlisten>
  /** The first start's install (copy or download), as the updater's progress. */
  onSelfInstallProgress(h: (p: UpdateProgress) => void): Promise<Unlisten>
  /** What a PC Setup fix that downloads is doing (Linux); its id is the check's. */
  onPcFixProgress(h: (p: RuntimeProgress) => void): Promise<Unlisten>
  /** While textures are made ready ahead, and once that ended. */
  onTexturesAhead(h: (now: TexturesAhead) => void): Promise<Unlisten>
}

export function createEvents(listen: ListenFn): Events {
  return {
    onProcessStatus: (h) => listen<ProcessStatus>('process-status', h),
    onProcessLog: (h) => listen<LogLine[]>('process-log', h),
    onGameFilesProgress: (h) => listen<GameFilesProgress>('gamefiles-progress', h),
    onRuntimeProgress: (h) => listen<RuntimeProgress>('runtime-progress', h),
    onModProgress: (h) => listen<ModProgress>('mod-progress', h),
    onUpdateProgress: (h) => listen<UpdateProgress>('update-progress', h),
    onLauncherStats: (h) => listen<LauncherStats>('launcher-stats', h),
    onPlaytimeChanged: (h) => listen<void>('playtime-changed', h),
    onSelfInstallProgress: (h) => listen<UpdateProgress>('selfinstall-progress', h),
    onPcFixProgress: (h) => listen<RuntimeProgress>('pcfix-progress', h),
    onTexturesAhead: (h) => listen<TexturesAhead>('textures-progress', h),
  }
}
