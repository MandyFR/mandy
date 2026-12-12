import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Events } from '../backend/events'
import type { GameFilesCheck, GameFilesProgress } from '../backend/types'
import { testConfig } from './fixtures/testConfig'
import { GameFilesStore } from './gamefiles.svelte'

const RESULT: GameFilesCheck = { state: 'ok', total: 3, problems: [], bytes: 10, seconds: 1, checkedAt: 100 }

function progress(doneFiles: number): GameFilesProgress {
  return { doneFiles, totalFiles: 3, doneBytes: doneFiles * 10, totalBytes: 30, file: `f${doneFiles}` }
}

function setup(checkGameFiles: () => Promise<GameFilesCheck>) {
  const handlers: ((p: GameFilesProgress) => void)[] = []
  const off = vi.fn()
  const events: Pick<Events, 'onGameFilesProgress'> = {
    onGameFilesProgress: (h) => {
      handlers.push(h)
      return Promise.resolve(off)
    },
  }
  const check = vi.fn(checkGameFiles)
  const cancelGameFilesCheck = vi.fn(() => Promise.resolve())
  const config = testConfig()
  const store = new GameFilesStore({
    commands: { checkGameFiles: check, cancelGameFilesCheck },
    events,
    config: () => config,
  })
  return { store, check, cancelGameFilesCheck, handlers, off, config }
}

describe('GameFilesStore', () => {
  test('starts idle', () => {
    expect(setup(() => Promise.resolve(RESULT)).store.state).toEqual({ kind: 'idle' })
  })

  test('progress events update the checking state, then the result is done and the listener is removed', async () => {
    let finish: (r: GameFilesCheck) => void = () => undefined
    const { store, handlers, off, check, config } = setup(() => new Promise((resolve) => (finish = resolve)))
    const running = store.start()
    await vi.waitFor(() => expect(check).toHaveBeenCalled())
    expect(check).toHaveBeenCalledWith(config)
    expect(store.state).toEqual({ kind: 'checking', progress: null })
    handlers[0]?.(progress(2))
    expect(store.state).toEqual({ kind: 'checking', progress: progress(2) })
    finish(RESULT)
    await running
    expect(store.state).toEqual({ kind: 'done', result: RESULT })
    expect(off).toHaveBeenCalledTimes(1)
  })

  test('the listener is in place before the command starts', async () => {
    const order: string[] = []
    const check = vi.fn(() => {
      order.push('check')
      return Promise.resolve(RESULT)
    })
    const store = new GameFilesStore({
      commands: { checkGameFiles: check, cancelGameFilesCheck: vi.fn() },
      events: {
        onGameFilesProgress: () => {
          order.push('listen')
          return Promise.resolve(() => undefined)
        },
      },
      config: testConfig,
    })
    await store.start()
    expect(order).toEqual(['listen', 'check'])
  })

  test('a second start while checking does nothing', async () => {
    const { store, check } = setup(() => new Promise(() => undefined))
    void store.start()
    await vi.waitFor(() => expect(check).toHaveBeenCalled())
    await store.start()
    expect(check).toHaveBeenCalledTimes(1)
  })

  test('cancel calls cancelGameFilesCheck while a check runs', async () => {
    const { store, check, cancelGameFilesCheck } = setup(() => new Promise(() => undefined))
    void store.start()
    await vi.waitFor(() => expect(check).toHaveBeenCalled())
    await store.cancel()
    expect(cancelGameFilesCheck).toHaveBeenCalledTimes(1)
  })

  test('cancel asks the backend nothing when no check runs (idle, then done)', async () => {
    const { store, cancelGameFilesCheck } = setup(() => Promise.resolve(RESULT))
    await store.cancel()
    await store.start()
    expect(store.state.kind).toBe('done')
    await store.cancel()
    expect(cancelGameFilesCheck).not.toHaveBeenCalled()
  })

  test('a cancelled check ends as done with the backend’s cancelled result', async () => {
    const cancelled: GameFilesCheck = { ...RESULT, state: 'cancelled' }
    const { store } = setup(() => Promise.resolve(cancelled))
    await store.start()
    expect(store.state).toEqual({ kind: 'done', result: cancelled })
  })

  test('a rejection is failed with Rust’s message and the listener is removed', async () => {
    const { store, off } = setup(() => Promise.reject(new BackendError('check_game_files', 'manifest missing')))
    await store.start()
    expect(store.state).toEqual({ kind: 'failed', message: 'manifest missing' })
    expect(off).toHaveBeenCalledTimes(1)
  })

  test('a progress event after the end is ignored', async () => {
    const { store, handlers } = setup(() => Promise.resolve(RESULT))
    await store.start()
    handlers[0]?.(progress(1))
    expect(store.state.kind).toBe('done')
  })

  test('a new start after a failure checks again from a clean state', async () => {
    let calls = 0
    const { store } = setup(() => (++calls === 1 ? Promise.reject(new Error('x')) : Promise.resolve(RESULT)))
    await store.start()
    expect(store.state.kind).toBe('failed')
    await store.start()
    expect(store.state).toEqual({ kind: 'done', result: RESULT })
  })
})
