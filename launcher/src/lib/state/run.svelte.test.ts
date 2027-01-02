import { render, screen } from '@testing-library/svelte'
import { flushSync } from 'svelte'
import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Commands } from '../backend/commands'
import type { Events, Unlisten } from '../backend/events'
import type { Config, LogLine, ProcessStatus, StartCheck } from '../backend/types'
import type { Notify, StoreNotice } from './notify'
import CrashNotice from '../../pages/play/CrashNotice.svelte'
import { RunStore } from './run.svelte'

const CONFIG = {
  language: 'en',
  paths: { gameDir: 'D:\\Copy', leonidaExe: 'C:\\Mandy\\bin\\leonida.exe' },
  launch: { engine: 'usual' },
} as unknown as Config

function status(patch: Partial<ProcessStatus>): ProcessStatus {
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

function setup(
  over: {
    startProcess?: Commands['startProcess']
    beforeStart?: () => Promise<void>
    runBlocked?: () => boolean
    notify?: Notify
    updating?: () => boolean
    startCheck?: () => Promise<StartCheck>
    usesPackage?: (id: string) => boolean
    withdraw?: (key: string) => void
    openSetup?: () => void
    chooseGame?: () => Promise<boolean>
  } = {},
) {
  const statusHandlers: ((s: ProcessStatus) => void)[] = []
  const logHandlers: ((l: LogLine[]) => void)[] = []
  const offStatus = vi.fn()
  const offLog = vi.fn()
  const startProcess = vi.fn(over.startProcess ?? (() => Promise.resolve()))
  const stopProcess = vi.fn(() => Promise.resolve())
  const beforeStart = vi.fn(over.beforeStart ?? (() => Promise.resolve()))
  const onEnded = vi.fn()
  const events: Pick<Events, 'onProcessStatus' | 'onProcessLog'> = {
    onProcessStatus: (h) => {
      statusHandlers.push(h)
      return Promise.resolve(offStatus as Unlisten)
    },
    onProcessLog: (h) => {
      logHandlers.push(h)
      return Promise.resolve(offLog as Unlisten)
    },
  }
  let diagnostic = false
  const store = new RunStore({
    commands: { startProcess, stopProcess },
    events,
    config: () => CONFIG,
    diagnostic: () => diagnostic,
    runBlocked: over.runBlocked ?? (() => false),
    runtimesBusy: () => false,
    notify: over.notify ?? (() => undefined),
    beforeStart,
    updating: over.updating,
    startCheck: over.startCheck,
    usesPackage: over.usesPackage,
    withdraw: over.withdraw,
    openSetup: over.openSetup,
    chooseGame: over.chooseGame,
    onEnded,
  })
  return {
    store,
    startProcess,
    stopProcess,
    beforeStart,
    onEnded,
    offStatus,
    offLog,
    emit: (s: Partial<ProcessStatus>) => statusHandlers.forEach((h) => h(status(s))),
    emitLog: (...texts: string[]) => logHandlers.forEach((h) => h(texts.map((text) => ({ source: 'stdout', text })))),
    setDiagnostic: (value: boolean) => (diagnostic = value),
  }
}

let cleanups: (() => void)[] = []
afterEach(() => {
  cleanups.forEach((c) => c())
  cleanups = []
})

/** Runs `body` inside an effect root, so `$state` reads and `$effect`s behave as in a component. */
function inRoot<T>(body: () => T): T {
  let result!: T
  cleanups.push(
    $effect.root(() => {
      result = body()
    }),
  )
  return result
}

describe('RunStore', () => {
  test('starts ready', () => {
    const s = inRoot(() => setup())
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('play() shows starting at once, and awaits beforeStart before startProcess(config, play, false)', async () => {
    const order: string[] = []
    let release!: () => void
    const gate = new Promise<void>((resolve) => (release = resolve))
    const s = inRoot(() =>
      setup({
        beforeStart: async () => {
          order.push('beforeStart:begin')
          await gate
          order.push('beforeStart:end')
        },
        startProcess: () => {
          order.push('startProcess')
          return Promise.resolve()
        },
      }),
    )
    const done = s.store.play()
    await Promise.resolve()
    expect(s.startProcess).not.toHaveBeenCalled()
    // The settings save can take a while on a busy disk: PLAY says it is starting before it ends.
    expect(s.store.state.kind).toBe('starting')
    release()
    await done
    expect(order).toEqual(['beforeStart:begin', 'beforeStart:end', 'startProcess'])
    expect(s.startProcess).toHaveBeenCalledWith(CONFIG, 'play', false)
    expect(s.store.state).toEqual({ kind: 'starting' })
  })

  test('play() and prepare() are refused while a start is blocked (a recommend answer writes settings.ini)', async () => {
    let blocked = true
    const s = inRoot(() => setup({ runBlocked: () => blocked }))
    await s.store.connect()
    await s.store.play()
    await s.store.prepare()
    expect(s.beforeStart).not.toHaveBeenCalled()
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
    blocked = false
    await s.store.prepare()
    expect(s.startProcess).toHaveBeenLastCalledWith(CONFIG, 'shaders', false)
    s.emit({ kind: 'shaders', active: false, message: 'Shaders ready' })
    await s.store.play()
    expect(s.startProcess).toHaveBeenLastCalledWith(CONFIG, 'play', false)
  })

  test('play() passes the diagnostic switch; prepare() never does', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    s.setDiagnostic(true)
    await s.store.play()
    expect(s.startProcess).toHaveBeenLastCalledWith(CONFIG, 'play', true)
    s.emit({ active: false, message: 'Play finished' })
    await s.store.prepare()
    expect(s.startProcess).toHaveBeenLastCalledWith(CONFIG, 'shaders', false)
  })

  test('a rejected startProcess ends in failed with the message Rust gave', async () => {
    const s = inRoot(() => setup({ startProcess: () => Promise.reject(new Error('An operation is already running')) }))
    await s.store.play()
    expect(s.store.state).toEqual({
      kind: 'failed',
      processKind: 'play',
      reason: 'other',
      message: 'An operation is already running',
      playedSecs: null,
      refused: true,
    })
    expect(s.onEnded).toHaveBeenCalledTimes(1)
  })

  test('a rejected Compile only ends in failed with its own kind', async () => {
    const s = inRoot(() => setup({ startProcess: () => Promise.reject(new Error('An operation is already running')) }))
    await s.store.prepare()
    expect(s.store.state).toMatchObject({ kind: 'failed', processKind: 'shaders', refused: true })
  })

  // The settings are saved before any start: when that fails, the Compile only is refused before the backend is asked,
  // and its notice still names the compile, not the game.
  test('a Compile only refused because the settings could not be saved first is titled as a compile', async () => {
    const s = inRoot(() => setup({ beforeStart: () => Promise.reject(new Error('settings not saved')) }))
    await s.store.prepare()
    const state = s.store.state
    expect(state).toMatchObject({
      kind: 'failed',
      processKind: 'shaders',
      refused: true,
      message: 'settings not saved',
    })
    if (state.kind !== 'failed') return
    const noop = (): void => {}
    const { unmount } = render(CrashNotice, {
      run: state,
      reachedPlaying: false,
      onconsole: noop,
      onexport: noop,
      onpaths: noop,
      oncompile: noop,
      ondismiss: noop,
    })
    expect(screen.getByRole('alert')).toHaveTextContent('Could not start the compile')
    unmount()
  })

  test('nothing starts while the launcher updates itself, and the notice says it is the update', async () => {
    const notices: StoreNotice[] = []
    const s = inRoot(() => setup({ updating: () => true, notify: (notice) => notices.push(notice) }))
    await s.store.play()
    await s.store.prepare()
    expect(s.beforeStart).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(notices.map((n) => n.title)).toEqual(
      Array(2).fill('Mandy is updating and restarts by itself: start the game after that.'),
    )
  })

  test('a string rejection is used as it is', async () => {
    const s = inRoot(() => setup({ startProcess: () => Promise.reject('plain text') }))
    await s.store.play()
    expect(s.store.state).toMatchObject({ kind: 'failed', message: 'plain text' })
  })

  test('a rejected beforeStart shows a failure and starts nothing', async () => {
    const s = inRoot(() => setup({ beforeStart: () => Promise.reject(new Error('settings not saved')) }))
    await s.store.play()
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toMatchObject({ kind: 'failed', message: 'settings not saved' })
  })

  test('a stop pressed while the settings are still being saved starts nothing and ends in ready', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => (release = resolve))
    const s = inRoot(() => setup({ beforeStart: () => gate }))
    await s.store.connect()
    const started = s.store.play()
    expect(s.store.state.kind).toBe('starting')
    // PLAY shows Starting, so a second press is a stop. Nothing runs yet: the backend has nothing to stop.
    await s.store.stop()
    expect(s.store.state).toEqual({ kind: 'stopping' })
    expect(s.stopProcess).not.toHaveBeenCalled()
    release()
    await started
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.store.active).toBe(false)
    expect(s.onEnded).toHaveBeenCalledTimes(1)
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(1)
  })

  test('that stop holds even when an end status comes during the save', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => (release = resolve))
    const s = inRoot(() => setup({ beforeStart: () => gate }))
    await s.store.connect()
    const started = s.store.play()
    await s.store.stop()
    s.emit({ active: false, message: 'Play finished' })
    expect(s.store.state).toEqual({ kind: 'ready' })
    release()
    await started
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('an end status during the save does not stick: the start that follows shows starting again', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => (release = resolve))
    const s = inRoot(() => setup({ beforeStart: () => gate }))
    await s.store.connect()
    const started = s.store.play()
    s.emit({ active: false, failed: true, reason: 'other', message: 'an earlier run', playedSecs: 3 })
    expect(s.store.state.kind).toBe('failed')
    release()
    await started
    expect(s.startProcess).toHaveBeenCalledTimes(1)
    expect(s.store.state).toEqual({ kind: 'starting' })
  })

  test('a save that fails after a stop was pressed ends in ready and keeps the reason in error', async () => {
    let refuse!: (error: Error) => void
    const gate = new Promise<void>((_, reject) => (refuse = reject))
    const s = inRoot(() => setup({ beforeStart: () => gate }))
    await s.store.connect()
    const started = s.store.play()
    await s.store.stop()
    refuse(new Error('settings not saved'))
    await started
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.store.error).toBe('settings not saved')
  })

  test('play() twice while starting calls startProcess once', async () => {
    const s = inRoot(() => setup())
    await Promise.all([s.store.play(), s.store.play()])
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(1)
    expect(s.beforeStart).toHaveBeenCalledTimes(1)
  })

  test('play() from failed starts again; from playing it does nothing', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emit({ active: false, failed: true, reason: 'device_lost', message: 'lost', playedSecs: 5 })
    expect(s.store.state.kind).toBe('failed')
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(2)
    expect(s.store.state.kind).toBe('starting')
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    expect(s.store.state.kind).toBe('playing')
    await s.store.play()
    await s.store.prepare()
    expect(s.startProcess).toHaveBeenCalledTimes(2)
  })

  test('stop() goes to stopping, then active:false goes to ready', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Game running' })
    await s.store.stop()
    expect(s.stopProcess).toHaveBeenCalledTimes(1)
    expect(s.store.state).toEqual({ kind: 'stopping' })
    s.emit({ active: false, message: 'Game stopped', playedSecs: 3 })
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('stop() from ready does nothing', async () => {
    const s = inRoot(() => setup())
    await s.store.stop()
    expect(s.stopProcess).not.toHaveBeenCalled()
    expect(s.store.state.kind).toBe('ready')
  })

  test('connect() feeds status and log events and returns an unlisten for both', async () => {
    const s = inRoot(() => setup())
    const off = await s.store.connect()
    await s.store.play()
    s.emit({ message: '@pipelines 0', done: 0, total: 10 })
    expect(s.store.state).toMatchObject({ kind: 'preparing', step: 'pipelines', total: 10 })
    s.emitLog('57.3 fps, 17.4 ms/frame')
    expect(s.store.state).toEqual({ kind: 'playing' })
    off()
    expect(s.offStatus).toHaveBeenCalledTimes(1)
    expect(s.offLog).toHaveBeenCalledTimes(1)
  })

  test("the game's frame line during a play run's preparing gives playing; a line merely holding N fps does not", async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emit({ message: '@pipelines 0', done: 0, total: 10 })
    expect(s.store.state.kind).toBe('preparing')
    s.emitLog('sample 60 fps')
    expect(s.store.state.kind).toBe('preparing')
    s.emitLog('sample 60.0 fps, 16.6 ms/frame')
    expect(s.store.state).toEqual({ kind: 'playing' })
  })

  test('a telemetry log during a shaders run changes nothing, in starting and in preparing', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.prepare()
    s.emit({ kind: 'shaders', message: 'Starting Prepare Shaders' })
    s.emitLog('sample 60 fps')
    expect(s.store.state).toEqual({ kind: 'starting' })
    s.emit({ kind: 'shaders', message: '@pipelines 0', done: 0, total: 10 })
    s.emitLog('sample 60 fps')
    expect(s.store.state.kind).toBe('preparing')
  })

  test('the run kind comes from the statuses: no status yet, no log; the end clears it', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emitLog('60 fps')
    expect(s.store.state).toEqual({ kind: 'starting' })
    s.emit({ message: 'Starting Play' })
    s.emit({ active: false, message: 'Play finished' })
    await s.store.play()
    s.emitLog('60 fps')
    expect(s.store.state).toEqual({ kind: 'starting' })
  })

  test('a profile status does not change the kind of the run', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.prepare()
    s.emit({ kind: 'shaders', message: 'Starting Prepare Shaders' })
    s.emit({ kind: 'profile', message: 'Applying NVIDIA shader profile' })
    s.emitLog('sample 60 fps')
    expect(s.store.state).toEqual({ kind: 'starting' })
  })

  test('a refused stop() restores the state, exposes the message, and a later end still gives ready', async () => {
    const s = inRoot(() => setup())
    s.stopProcess.mockRejectedValueOnce(new Error('Nothing to stop (sample)'))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    expect(s.store.state).toEqual({ kind: 'playing' })
    expect(s.store.error).toBeNull()
    await s.store.stop().catch(() => undefined)
    expect(s.store.state).toEqual({ kind: 'playing' })
    expect(s.store.error).toBe('Nothing to stop (sample)')
    s.emit({ active: false, message: 'Play finished', playedSecs: 8 })
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.store.error).toBeNull()
  })

  test('a start refused while stop() is pending ends in ready with the message in error', async () => {
    let refuse!: (e: Error) => void
    const s = inRoot(() => setup({ startProcess: () => new Promise<void>((_, reject) => (refuse = reject)) }))
    await s.store.connect()
    const starting = s.store.play()
    await vi.waitFor(() => expect(s.store.state.kind).toBe('starting'))
    await s.store.stop()
    expect(s.store.state).toEqual({ kind: 'stopping' })
    refuse(new Error('The game files are being checked (sample)'))
    await starting
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.store.error).toBe('The game files are being checked (sample)')
    expect(s.onEnded).toHaveBeenCalledTimes(1)
    void s.store.play()
    await vi.waitFor(() => expect(s.store.state.kind).toBe('starting'))
    expect(s.store.error).toBeNull()
  })

  test('a refused stop() restores a preparing state as it was', async () => {
    const s = inRoot(() => setup())
    s.stopProcess.mockRejectedValueOnce('plain refusal')
    await s.store.connect()
    await s.store.play()
    s.emit({ message: '@pipelines 5', done: 1, total: 9 })
    const before = s.store.state
    await s.store.stop().catch(() => undefined)
    expect(s.store.state).toBe(before)
    expect(s.store.error).toBe('plain refusal')
    expect(s.onEnded).not.toHaveBeenCalled()
  })

  test('a refused stop keeps its error through progress statuses while preparing; a change of state clears it', async () => {
    const s = inRoot(() => setup())
    s.stopProcess.mockRejectedValueOnce(new Error('refused'))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: '@pipelines 40', done: 10, total: 100 })
    await s.store.stop().catch(() => undefined)
    expect(s.store.error).toBe('refused')
    s.emit({ message: '@pipelines 40', done: 10, total: 100 })
    expect(s.store.error).toBe('refused')
    s.emit({ message: '@pipelines 30', done: 20, total: 100 })
    expect(s.store.state).toMatchObject({ kind: 'preparing', done: 20 })
    expect(s.store.error).toBe('refused')
    s.emit({ message: '' })
    expect(s.store.state).toEqual({ kind: 'playing' })
    expect(s.store.error).toBeNull()
  })

  test('the stop error is cleared by the next successful stop, play or prepare', async () => {
    const s = inRoot(() => setup())
    s.stopProcess.mockRejectedValueOnce(new Error('refused'))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    await s.store.stop().catch(() => undefined)
    expect(s.store.error).toBe('refused')
    await s.store.stop()
    expect(s.store.error).toBeNull()
    expect(s.store.state).toEqual({ kind: 'stopping' })
    s.emit({ active: false, message: 'Game stopped' })
    s.stopProcess.mockRejectedValueOnce(new Error('refused again'))
    await s.store.play()
    await s.store.stop().catch(() => undefined)
    expect(s.store.error).toBe('refused again')
    s.emit({ active: false, message: 'Play finished' })
    expect(s.store.error).toBeNull()
  })

  test('a status that ends the run while stop() is refused is not undone', async () => {
    let refuse!: (e: Error) => void
    const s = inRoot(() => setup())
    s.stopProcess.mockImplementationOnce(() => new Promise<void>((_, reject) => (refuse = reject)))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    const stopping = s.store.stop().catch(() => undefined)
    s.emit({ active: false, message: 'Game stopped' })
    refuse(new Error('late refusal'))
    await stopping
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('a stop refused after its run ended says nothing about the next run, even one that reached playing', async () => {
    let refuse!: (e: Error) => void
    const s = inRoot(() => setup())
    s.stopProcess.mockImplementationOnce(() => new Promise<void>((_, reject) => (refuse = reject)))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    const stopping = s.store.stop().catch(() => undefined)
    s.emit({ active: false, message: 'Game stopped' })
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    expect(s.store.state).toEqual({ kind: 'playing' })
    refuse(new Error('late refusal'))
    await stopping
    expect(s.store.state).toEqual({ kind: 'playing' })
    expect(s.store.error).toBeNull()
  })

  test("a stop refused after its run ended does not undo the next run's own stop", async () => {
    let refuse!: (e: Error) => void
    const s = inRoot(() => setup())
    s.stopProcess.mockImplementationOnce(() => new Promise<void>((_, reject) => (refuse = reject)))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    const first = s.store.stop().catch(() => undefined)
    s.emit({ active: false, message: 'Game stopped' })
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    s.stopProcess.mockImplementationOnce(() => new Promise<void>(() => undefined))
    void s.store.stop()
    expect(s.store.state).toEqual({ kind: 'stopping' })
    refuse(new Error('late refusal'))
    await first
    expect(s.store.state).toEqual({ kind: 'stopping' })
    expect(s.store.error).toBeNull()
  })

  test('active: from the moment a start is accepted (the settings still being saved) until the run ends', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => (release = resolve))
    const s = inRoot(() => setup({ beforeStart: () => gate }))
    await s.store.connect()
    expect(s.store.active).toBe(false)
    const started = s.store.play()
    expect(s.store.state.kind).toBe('starting')
    expect(s.store.active).toBe(true)
    release()
    await started
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    expect(s.store.state.kind).toBe('playing')
    expect(s.store.active).toBe(true)
    s.emit({ active: false, message: 'Play finished' })
    expect(s.store.active).toBe(false)
    // A start refused by the backend ends it too.
    s.startProcess.mockImplementationOnce(() => Promise.reject(new Error('refused')))
    await s.store.play()
    expect(s.store.state.kind).toBe('failed')
    expect(s.store.active).toBe(false)
  })

  test('dismiss() clears a failure', async () => {
    const s = inRoot(() => setup({ startProcess: () => Promise.reject(new Error('x')) }))
    await s.store.play()
    s.store.dismiss()
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('onEnded is called once per transition into ready or failed from an active state', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    // ready -> starting: not an end
    await s.store.play()
    expect(s.onEnded).not.toHaveBeenCalled()
    // starting -> ready (finished)
    s.emit({ active: false, message: 'Play finished', playedSecs: 1 })
    expect(s.onEnded).toHaveBeenCalledTimes(1)
    // ready -> ready (stray end event): not an end
    s.emit({ active: false, message: 'Play finished' })
    expect(s.onEnded).toHaveBeenCalledTimes(1)
    // starting -> playing -> failed
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    s.emit({ active: false, failed: true, reason: 'other', message: 'boom', playedSecs: 9 })
    expect(s.onEnded).toHaveBeenCalledTimes(2)
    // failed -> ready by dismiss: not an end
    s.store.dismiss()
    expect(s.onEnded).toHaveBeenCalledTimes(2)
    // stopping -> ready
    await s.store.play()
    await s.store.stop()
    s.emit({ active: false, message: 'Game stopped' })
    expect(s.onEnded).toHaveBeenCalledTimes(3)
  })

  test('state is reactive', async () => {
    const seen: string[] = []
    const s = inRoot(() => {
      const made = setup()
      $effect(() => {
        seen.push(made.store.state.kind)
      })
      return made
    })
    flushSync()
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    flushSync()
    s.emitLog('60 fps')
    flushSync()
    expect(seen).toEqual(['ready', 'starting', 'playing'])
  })
})

describe('clearError and reachedPlaying', () => {
  test('clearError empties the error of a refused stop, and does nothing without one', async () => {
    const s = inRoot(() => setup())
    s.stopProcess.mockRejectedValueOnce(new Error('refused'))
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    await s.store.stop().catch(() => undefined)
    expect(s.store.error).toBe('refused')
    s.store.clearError()
    expect(s.store.error).toBeNull()
    expect(s.store.state).toEqual({ kind: 'starting' })
    s.store.clearError()
    expect(s.store.error).toBeNull()
  })

  test('reachedPlaying: false at first, true once the game plays, kept by the failure, false again for the next run', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    expect(s.store.reachedPlaying).toBe(false)
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    expect(s.store.reachedPlaying).toBe(false)
    s.emitLog('60 fps')
    expect(s.store.state).toEqual({ kind: 'playing' })
    expect(s.store.reachedPlaying).toBe(true)
    s.emit({ active: false, failed: true, reason: 'device_lost', playedSecs: 900, message: 'x' })
    expect(s.store.state.kind).toBe('failed')
    expect(s.store.reachedPlaying).toBe(true)
    s.store.dismiss()
    await s.store.play()
    expect(s.store.state.kind).toBe('starting')
    expect(s.store.reachedPlaying).toBe(false)
  })

  test('reachedPlaying: a compile that never gets to play, then fails, has not reached it', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    s.emit({ message: '@shaders 10', done: 1, total: 9 })
    expect(s.store.state.kind).toBe('preparing')
    s.emit({ active: false, failed: true, reason: 'access_violation', playedSecs: 900, message: 'x' })
    expect(s.store.state.kind).toBe('failed')
    expect(s.store.reachedPlaying).toBe(false)
  })

  test('reachedPlaying: a failure that comes straight from ready (its start was missed) has not reached it', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    await s.store.stop()
    s.emit({ active: false, message: 'Game stopped' })
    expect(s.store.state.kind).toBe('ready')
    s.emit({ active: false, failed: true, reason: 'device_lost', playedSecs: 900, message: 'x' })
    expect(s.store.state.kind).toBe('failed')
    expect(s.store.reachedPlaying).toBe(false)
  })

  test('reachedPlaying: a new run started from failed resets it, a stop and a restart too', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emitLog('60 fps')
    await s.store.stop()
    s.emit({ active: false, message: 'Game stopped' })
    expect(s.store.state.kind).toBe('ready')
    await s.store.play()
    expect(s.store.reachedPlaying).toBe(false)
  })
})

describe('a shader preparation that left the pipeline list unmade', () => {
  async function ended(kind: 'shaders' | 'play', message: string, failed = false): Promise<StoreNotice[]> {
    const said: StoreNotice[] = []
    const s = inRoot(() => setup({ notify: (notice) => said.push(notice) }))
    await s.store.connect()
    await (kind === 'shaders' ? s.store.prepare() : s.store.play())
    s.emit({ kind, message: kind === 'shaders' ? 'Preparing shaders' : 'Game running' })
    s.emit({ kind, active: false, message, failed })
    return said
  }

  test('says why in a notice: failed or given up is a warning, stopped is information', async () => {
    const key = 'run.shaders_end'
    expect(await ended('shaders', "Prepare Shaders ended: the pipeline list's precompile failed")).toEqual([
      {
        tone: 'warn',
        title: 'Compile failed',
        body: 'Some pipelines were not compiled. The next compile or start tries again.',
        key,
      },
    ])
    expect(await ended('shaders', "Prepare Shaders ended: the pipeline list's precompile was stopped")).toEqual([
      {
        tone: 'info',
        title: 'Compile stopped',
        body: 'Some pipelines were not compiled. The next compile or start goes on.',
        key,
      },
    ])
    // For the second time: it did run and fail, but nobody tries it again, so that is not what the player reads.
    expect(
      await ended(
        'shaders',
        "Prepare Shaders ended: the pipeline list's precompile failed for the second time; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
      ),
    ).toEqual([
      {
        tone: 'warn',
        title: 'Compile failed',
        body: 'It failed twice on this PC, so it is not tried again until the driver or the pipeline list changes (a Mandy update), or the shader cache is cleared in Settings. Until then the game compiles the missing pipelines while playing.',
        key,
      },
    ])
    // Left alone for a while. Not that the next start does not try it: with more memory free it does, and the reason may ask the player to see to that.
    expect(
      await ended(
        'shaders',
        "Prepare Shaders ended: the pipeline list's precompile failed; it is not tried again right away, but later",
      ),
    ).toEqual([
      {
        tone: 'warn',
        title: 'Compile failed',
        body: 'Some pipelines were not compiled. It is not tried again right away, but later: the log says when. Until then the game compiles what it needs while playing.',
        key,
      },
    ])
    // Given up: Compile now would only repeat the skip, so the notice says what makes the game try again.
    expect(
      await ended(
        'shaders',
        "Prepare Shaders ended: the pipeline list's precompile failed twice on this PC; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
      ),
    ).toEqual([
      {
        tone: 'warn',
        title: 'Compile skipped',
        body: 'It failed twice on this PC, so it is not tried again until the driver or the pipeline list changes (a Mandy update), or the shader cache is cleared in Settings. Until then the game compiles the missing pipelines while playing.',
        key,
      },
    ])
  })

  test('a precompile that could not be set up or started says so in a warning: the next compile or start tries again', async () => {
    expect(await ended('shaders', "Prepare Shaders ended: the pipeline list's precompile could not start")).toEqual([
      {
        tone: 'warn',
        title: 'Compile could not start',
        body: 'The compile could not be set up or started, so no pipeline was compiled. The next compile or start tries again; the log says why.',
        key: 'run.shaders_end',
      },
    ])
  })

  test('the run itself ends well: ready, not failed', async () => {
    const s = inRoot(() => setup())
    await s.store.connect()
    await s.store.prepare()
    s.emit({ kind: 'shaders', active: false, message: "Prepare Shaders ended: the pipeline list's precompile failed" })
    expect(s.store.state).toEqual({ kind: 'ready' })
  })

  test('a preparation that finished, was cancelled or crashed, and a PLAY run, say nothing more', async () => {
    expect(await ended('shaders', 'Prepare Shaders finished')).toEqual([])
    expect(await ended('shaders', 'Operation canceled')).toEqual([])
    expect(await ended('shaders', 'Shader preparation crashed (0xC0000005).', true)).toEqual([])
    expect(await ended('play', 'Play finished')).toEqual([])
  })
})

describe('a question before a start', () => {
  const CLEAR: StartCheck = {
    missing: [],
    missingCount: 0,
    archives: 79,
    notTheGame: false,
    room: null,
    memory: null,
    gone: [],
    hungry: null,
    metal: false,
  }
  const LACKS: StartCheck = { ...CLEAR, missing: ['audio.rpf'], missingCount: 1 }

  function asking(check: () => Promise<StartCheck>, chooseGame?: () => Promise<boolean>) {
    const notices: StoreNotice[] = []
    const withdraw = vi.fn()
    const openSetup = vi.fn()
    const notify = (notice: StoreNotice) => void notices.push(notice)
    const s = inRoot(() => setup({ startCheck: check, notify, withdraw, openSetup, chooseGame }))
    return { ...s, notices, withdraw, openSetup }
  }

  test('a folder without the game starts nothing until another one is picked', async () => {
    const none: StartCheck = { ...LACKS, missingCount: 79, notTheGame: true }
    const answers = [none, none, CLEAR]
    const picks = [false, true]
    const chooseGame = vi.fn(() => Promise.resolve(picks.shift() ?? false))
    const s = asking(() => Promise.resolve(answers.shift() ?? CLEAR), chooseGame)
    await s.store.play()
    const [notice] = s.notices
    expect(notice).toMatchObject({ tone: 'error', title: 'This is not the whole game', key: 'run.start_question' })
    expect(notice?.actions?.map((a) => a.label)).toEqual(['Choose folder'])
    expect(s.store.state).toEqual({ kind: 'ready' })
    // The picker closed without a folder: nothing changes.
    notice?.actions?.[0]?.onclick()
    await vi.waitFor(() => expect(chooseGame).toHaveBeenCalledTimes(1))
    expect(answers).toHaveLength(2)
    // PLAY again says it again, then the right folder is picked: the game starts from there.
    await s.store.play()
    expect(s.notices).toHaveLength(2)
    expect(s.startProcess).not.toHaveBeenCalled()
    s.notices[1]?.actions?.[0]?.onclick()
    await vi.waitFor(() => expect(s.startProcess).toHaveBeenCalledWith(CONFIG, 'play', false))
  })

  describe('about the memory', () => {
    const GB = 1024 ** 3
    const short = (has: number): StartCheck => ({
      ...CLEAR,
      memory: { why: 'setting', has: has * GB, needed: 39 * GB, drive: 'C:' },
    })
    afterEach(() => localStorage.clear())

    test('leads to PC Setup, which starts nothing', async () => {
      const s = asking(() => Promise.resolve(short(36)))
      await s.store.play()
      expect(s.notices[0]?.actions?.map((a) => a.label)).toEqual(['Open PC Setup', 'Start anyway'])
      s.notices[0]?.actions?.[0]?.onclick()
      expect(s.openSetup).toHaveBeenCalledTimes(1)
      expect(s.withdraw).toHaveBeenLastCalledWith('run.start_question')
      expect(s.startProcess).not.toHaveBeenCalled()
      // Nothing was put right: the next PLAY asks again.
      await s.store.play()
      expect(s.notices).toHaveLength(2)
    })

    test('once refused, is not asked again at the next openings, until there is less of it', async () => {
      const first = asking(() => Promise.resolve(short(36)))
      await first.store.play()
      first.notices[0]?.actions?.[1]?.onclick()
      await vi.waitFor(() => expect(first.startProcess).toHaveBeenCalledTimes(1))

      const next = asking(() => Promise.resolve(short(36)))
      await next.store.play()
      expect(next.startProcess).toHaveBeenCalledTimes(1)
      expect(next.notices).toEqual([])

      const less = asking(() => Promise.resolve(short(20)))
      await less.store.play()
      expect(less.startProcess).not.toHaveBeenCalled()
      expect(less.notices).toHaveLength(1)
    })

    test('does not hold a preparation of the shaders alone', async () => {
      const s = asking(() => Promise.resolve(short(36)))
      await s.store.prepare()
      expect(s.startProcess).toHaveBeenCalledWith(CONFIG, 'shaders', false)
    })
  })

  test('holds the start until the player says to start anyway, then asks no more about the same thing', async () => {
    let lacks = LACKS
    const s = asking(() => Promise.resolve(lacks))
    await s.store.play()
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.store.active).toBe(false)
    const [notice] = s.notices
    expect(notice).toMatchObject({ tone: 'warn', title: 'Game files are missing', key: 'run.start_question' })
    expect(notice?.actions?.map((a) => a.label)).toEqual(['Start anyway'])

    notice?.actions?.[0]?.onclick()
    await vi.waitFor(() => expect(s.startProcess).toHaveBeenCalledWith(CONFIG, 'play', false))
    expect(s.withdraw).toHaveBeenCalledWith('run.start_question')
    expect(s.notices).toHaveLength(1)

    // The run ends; the same files are still missing.
    await s.store.connect()
    s.emit({ active: false })
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(2)
    // One more is.
    s.emit({ active: false })
    lacks = { ...CLEAR, missing: ['audio.rpf', 'levels.rpf'], missingCount: 2 }
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(2)
    expect(s.notices).toHaveLength(2)
  })

  test('a Compile only held back starts as a Compile only', async () => {
    const s = asking(() => Promise.resolve(LACKS))
    await s.store.prepare()
    s.notices[0]?.actions?.[0]?.onclick()
    await vi.waitFor(() => expect(s.startProcess).toHaveBeenCalledWith(CONFIG, 'shaders', false))
  })

  test('files that went are said once a start of the game, for the packages the card uses, and hold nothing back', async () => {
    const notices: StoreNotice[] = []
    const gone = [
      { package: 'dlss', file: 'dlss\\nvngx_dlss.dll' },
      { package: 'mfg', file: 'mfg\\MFGUnlocker.dll' },
    ]
    const s = inRoot(() =>
      setup({
        startCheck: () => Promise.resolve({ ...CLEAR, gone }),
        usesPackage: (id) => id === 'dlss',
        notify: (notice) => notices.push(notice),
      }),
    )
    await s.store.connect()
    await s.store.prepare()
    expect(notices).toEqual([])
    s.emit({ kind: 'shaders', active: false })
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(2)
    expect(notices).toHaveLength(1)
    expect(notices[0]?.body).toMatch(/^Not in C:\\Mandy\\bin: dlss\\nvngx_dlss\.dll\. /)
  })

  test('a check that fails holds nothing back', async () => {
    const s = asking(() => Promise.reject(new Error('no answer')))
    await s.store.play()
    expect(s.startProcess).toHaveBeenCalledTimes(1)
    expect(s.notices).toEqual([])
  })

  test('a stop pressed meanwhile starts nothing and asks nothing', async () => {
    let answer!: (check: StartCheck) => void
    const s = asking(() => new Promise((resolve) => (answer = resolve)))
    const started = s.store.play()
    await vi.waitFor(() => expect(answer).toBeDefined())
    await s.store.stop()
    answer(LACKS)
    await started
    expect(s.store.state).toEqual({ kind: 'ready' })
    expect(s.startProcess).not.toHaveBeenCalled()
    expect(s.stopProcess).not.toHaveBeenCalled()
    expect(s.notices).toEqual([])
  })
})

describe('why the shaders were not prepared', () => {
  const ROOM = 'drive C: lacks 3.2 GB for the shaders'

  async function telling() {
    const notices: StoreNotice[] = []
    const s = inRoot(() => setup({ notify: (notice) => notices.push(notice) }))
    await s.store.connect()
    return { ...s, notices }
  }

  test('PLAY says it once a run, when the game says it', async () => {
    const s = await telling()
    for (let run = 1; run <= 2; run++) {
      await s.store.play()
      s.emit({ message: 'Starting Play' })
      expect(s.notices).toHaveLength(run - 1)
      s.emit({ message: '', unmadeWhy: ROOM })
      s.emit({ message: 'Game running', unmadeWhy: ROOM })
      s.emit({ active: false, unmadeWhy: ROOM })
      expect(s.notices).toHaveLength(run)
    }
    expect(s.notices[0]).toMatchObject({
      tone: 'warn',
      title: 'The shaders are not all prepared',
      body:
        'Drive C: is 3.2 GiB short. Free that much, then start again. The game makes the rest while playing, and ' +
        'stutters meanwhile.',
    })
  })

  test('a game in which frame generation made no picture says so at its end, once, with the way out', async () => {
    const s = await telling()
    await s.store.play()
    s.emit({ message: 'Starting Play' })
    s.emit({ message: 'Game running', generatedNone: true })
    expect(s.notices).toHaveLength(0)
    s.emit({ active: false, generatedNone: true })
    expect(s.notices).toHaveLength(1)
    expect(s.notices[0]).toMatchObject({ tone: 'warn', title: 'Frame generation made no picture' })
    s.emit({ kind: 'shaders', active: false, generatedNone: false })
    expect(s.notices).toHaveLength(1)
  })

  test('a Compile only says it with its end', async () => {
    const s = await telling()
    const end = (message: string, unmadeWhy?: string) => {
      s.emit({ kind: 'shaders', active: false, message, unmadeWhy })
      return s.notices.at(-1)?.body
    }
    const failed = "Prepare Shaders ended: the pipeline list's precompile failed"
    const notStarted = "Prepare Shaders ended: the pipeline list's precompile could not start"
    expect(end(failed, 'no card')).toBe(
      'The game says: no card. Some pipelines were not compiled. The next compile or start tries again.',
    )
    expect(end(failed)).toBe('Some pipelines were not compiled. The next compile or start tries again.')
    const last = `${failed} for the second time; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared`
    expect(end(last, 'no card')).toMatch(
      /^The game says: no card\. It failed twice on this PC, so it is not tried again until /,
    )
    const rests = `${failed}; it is not tried again right away, but later`
    expect(end(rests, 'no memory')).toMatch(
      /^The game says: no memory\. Some pipelines were not compiled\. It is not tried again right away, but later/,
    )
    expect(end(notStarted, ROOM)).toBe('Drive C: is 3.2 GiB short. Free that much, then start again.')
    expect(end(notStarted)).toMatch(/the log says why\.$/)
    expect(s.notices).toHaveLength(6)
  })
})
