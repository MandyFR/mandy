import type { Backend, Commands, Events } from '../../backend'
import { createMockBackend } from '../../backend/mock/mockBackend'
import type { ScenarioName } from '../../backend/mock/scenarios'
import type {
  Bootstrap,
  LauncherStats,
  LogLine,
  ProcessStatus,
  RuntimeProgress,
  UpdateProgress,
} from '../../backend/types'
import type { FileDrag, WindowControls } from '../../backend/window'

type Handler<T> = (payload: T) => void

function bus<T>() {
  const handlers = new Set<Handler<T>>()
  return {
    on(h: Handler<T>): () => void {
      handlers.add(h)
      return () => handlers.delete(h)
    },
    emit(payload: T): void {
      for (const h of [...handlers]) h(payload)
    },
    get size(): number {
      return handlers.size
    },
  }
}

export interface TestBackendOptions {
  scenario?: ScenarioName
  commands?: Partial<Commands>
  bootstrap?: (boot: Bootstrap) => Bootstrap
  window?: Partial<WindowControls>
  /** What isMaximized answers (change it with `setMaximized`). */
  maximized?: boolean
}

/**
 * The mock backend with its commands recorded (`calls[name]` is the list of argument lists), the process events under
 * the test's hand (and the update's progress), and a window whose calls are recorded and whose size and focus changes
 * can be emitted.
 */
export function testBackend(options: TestBackendOptions = {}) {
  const base = createMockBackend(options.scenario ?? 'ready')
  const calls: Record<string, unknown[][]> = {}
  const merged: Record<string, (...args: never[]) => unknown> = { ...base.commands, ...options.commands }
  if (options.bootstrap) {
    const original = merged.bootstrap as () => Promise<Bootstrap>
    const transform = options.bootstrap
    merged.bootstrap = () => original().then(transform)
  }
  const commands = Object.fromEntries(
    Object.entries(merged).map(([name, fn]) => [
      name,
      (...args: unknown[]) => {
        ;(calls[name] ??= []).push(args)
        return (fn as (...a: unknown[]) => unknown)(...args)
      },
    ]),
  ) as unknown as Commands

  const status = bus<ProcessStatus>()
  const log = bus<LogLine[]>()
  const stats = bus<LauncherStats>()
  const playtime = bus<void>()
  const update = bus<UpdateProgress>()
  const files = bus<FileDrag>()
  const selfInstall = bus<UpdateProgress>()
  const pcFix = bus<RuntimeProgress>()
  const events: Events = {
    ...base.events,
    onProcessStatus: (h) => Promise.resolve(status.on(h)),
    onProcessLog: (h) => Promise.resolve(log.on(h)),
    onLauncherStats: (h) => Promise.resolve(stats.on(h)),
    onPlaytimeChanged: (h) => Promise.resolve(playtime.on(h)),
    onUpdateProgress: (h) => Promise.resolve(update.on(h)),
    onSelfInstallProgress: (h) => Promise.resolve(selfInstall.on(h)),
    onPcFixProgress: (h) => Promise.resolve(pcFix.on(h)),
  }

  let maximized = options.maximized ?? false
  let minimized = false
  let focused = true
  const resized = bus<void>()
  const focus = bus<boolean>()
  const windowCalls = { minimize: 0, toggleMaximize: 0, close: 0 }
  const win: WindowControls = {
    ...base.window,
    minimize: () => {
      windowCalls.minimize++
      return Promise.resolve()
    },
    toggleMaximize: () => {
      windowCalls.toggleMaximize++
      return Promise.resolve()
    },
    close: () => {
      windowCalls.close++
      return Promise.resolve()
    },
    isMaximized: () => Promise.resolve(maximized),
    isMinimized: () => Promise.resolve(minimized),
    onResized: (h) => Promise.resolve(resized.on(() => h())),
    isFocused: () => Promise.resolve(focused),
    onFocusChanged: (h) => Promise.resolve(focus.on(h)),
    onFiles: (h) => Promise.resolve(files.on(h)),
    ...options.window,
  }

  const backend: Backend = { commands, events, window: win, dialogs: base.dialogs }
  return {
    backend,
    calls,
    windowCalls,
    emit: {
      status: (s: ProcessStatus) => status.emit(s),
      log: (lines: LogLine[]) => log.emit(lines),
      stats: (s: LauncherStats) => stats.emit(s),
      updateProgress: (p: UpdateProgress) => update.emit(p),
      /** Files dragged over the window, or dropped on it. */
      files: (drag: FileDrag) => files.emit(drag),
      selfInstallProgress: (p: UpdateProgress) => selfInstall.emit(p),
      pcFixProgress: (p: RuntimeProgress) => pcFix.emit(p),
    },
    /** Moves the window to maximised or normal and tells the resize listeners. */
    setMaximized(value: boolean) {
      maximized = value
      resized.emit()
    },
    /** Minimises or restores the window and tells the resize listeners (in Tauri a minimise is a resize). */
    setMinimized(value: boolean) {
      minimized = value
      resized.emit()
    },
    /** Gives the window the focus or takes it away, as the Tauri window's focus event tells it. */
    setFocused(value: boolean) {
      focused = value
      focus.emit(value)
    },
    listeners: () => ({
      status: status.size,
      log: log.size,
      stats: stats.size,
      resized: resized.size,
      focus: focus.size,
      files: files.size,
    }),
  }
}

export function processStatus(patch: Partial<ProcessStatus>): ProcessStatus {
  return {
    kind: 'play',
    active: true,
    message: '',
    done: null,
    total: null,
    failed: false,
    diagnostic: false,
    reason: null,
    playedSecs: null,
    ...patch,
  }
}
