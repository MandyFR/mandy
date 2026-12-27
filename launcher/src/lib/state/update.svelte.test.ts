import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Events } from '../backend/events'
import type { UpdateInfo, UpdateProgress } from '../backend/types'
import { i18n, t } from '../i18n/index.svelte'
import { testConfig } from './fixtures/testConfig'
import { UpdateStore } from './update.svelte'

function info(patch: Partial<UpdateInfo> = {}): UpdateInfo {
  return {
    currentVersion: '1.0.0',
    latestVersion: '1.1.0',
    updateAvailable: true,
    releaseName: 'Mandy 1.1.0',
    releaseUrl: 'https://example.invalid/r',
    notes: '',
    assetSize: 10,
    ...patch,
  }
}

function progress(bytes: number): UpdateProgress {
  return { stage: 'download', message: 'Downloading', bytes, total: 100 }
}

function setup(
  over: {
    checkUpdate?: () => Promise<UpdateInfo>
    installUpdate?: () => Promise<UpdateInfo>
    processActive?: boolean
    runtimeBusy?: boolean
  } = {},
) {
  const handlers: ((p: UpdateProgress) => void)[] = []
  const off = vi.fn()
  const events: Pick<Events, 'onUpdateProgress'> = {
    onUpdateProgress: (h) => {
      handlers.push(h)
      return Promise.resolve(off)
    },
  }
  const checkUpdate = vi.fn(over.checkUpdate ?? (() => Promise.resolve(info())))
  const installUpdate = vi.fn(over.installUpdate ?? (() => Promise.resolve(info())))
  const config = testConfig()
  const notify = vi.fn()
  const installed = vi.fn(async () => {})
  const store = new UpdateStore({
    commands: { checkUpdate, installUpdate },
    events,
    config: () => config,
    processActive: () => over.processActive ?? false,
    runtimeBusy: () => over.runtimeBusy ?? false,
    installed,
    notify,
  })
  return { store, checkUpdate, installUpdate, handlers, off, notify, installed }
}

describe('UpdateStore.check', () => {
  test('starts idle', () => {
    expect(setup().store.state).toEqual({ kind: 'idle' })
  })

  test('is available when the backend says an update exists', async () => {
    const { store } = setup()
    await store.check()
    expect(store.state).toEqual({ kind: 'available', info: info() })
  })

  test('is up to date otherwise', async () => {
    const { store } = setup({ checkUpdate: () => Promise.resolve(info({ updateAvailable: false })) })
    await store.check()
    expect(store.state).toEqual({ kind: 'up-to-date' })
  })

  test('shows checking meanwhile', async () => {
    let finish: (i: UpdateInfo) => void = () => undefined
    const { store } = setup({ checkUpdate: () => new Promise((resolve) => (finish = resolve)) })
    const running = store.check()
    expect(store.state).toEqual({ kind: 'checking' })
    finish(info())
    await running
  })

  test('a rejection is failed with Rust’s message', async () => {
    const { store } = setup({ checkUpdate: () => Promise.reject(new BackendError('check_update', 'offline')) })
    await store.check()
    expect(store.state).toEqual({ kind: 'failed', message: 'offline' })
  })

  test('a launcher left open finds the release that came out, and says nothing of a failure', async () => {
    const answers = [
      () => Promise.resolve(info({ updateAvailable: false })),
      () => Promise.reject(new BackendError('check_update', 'offline')),
      () => Promise.resolve(info()),
    ]
    const { store, checkUpdate } = setup({ checkUpdate: () => answers.shift()!() })
    await store.again()
    expect(checkUpdate).not.toHaveBeenCalled()
    await store.check()
    await store.again()
    expect(store.state).toEqual({ kind: 'up-to-date' })
    await store.again()
    expect(store.state).toEqual({ kind: 'available', info: info() })
    await store.again()
    expect(checkUpdate).toHaveBeenCalledTimes(3)
  })

  test('a launcher opened without a network asks again too', async () => {
    const answers = [() => Promise.reject(new BackendError('check_update', 'offline')), () => Promise.resolve(info())]
    const { store } = setup({ checkUpdate: () => answers.shift()!() })
    await store.check()
    await store.again()
    expect(store.state).toEqual({ kind: 'available', info: info() })
  })

  test('a check while checking or installing does nothing', async () => {
    const { store, checkUpdate } = setup({ installUpdate: () => new Promise(() => undefined) })
    await store.check()
    void store.install()
    await store.check()
    expect(checkUpdate).toHaveBeenCalledTimes(1)
    expect(store.state.kind).toBe('installing')
  })
})

describe('UpdateStore.install', () => {
  test('goes to installing with the progress events, passes leonida.exe and removes the listener', async () => {
    let finish: (i: UpdateInfo) => void = () => undefined
    const { store, installUpdate, handlers, off } = setup({
      installUpdate: () => new Promise((resolve) => (finish = resolve)),
    })
    await store.check()
    const running = store.install()
    await vi.waitFor(() => expect(installUpdate).toHaveBeenCalledWith('C:/game/leonida.exe'))
    expect(store.state).toEqual({ kind: 'installing', progress: null })
    handlers[0]?.(progress(40))
    expect(store.state).toEqual({ kind: 'installing', progress: progress(40) })
    finish(info())
    await running
    expect(store.state).toEqual({ kind: 'installing', progress: progress(40) })
    expect(off).toHaveBeenCalledTimes(1)
  })

  test('where the launcher goes on (Linux), it is told the leonida.exe that is there, and is up to date', async () => {
    const done = { ...info(), latestVersion: '2.2.1', updateAvailable: false, installed: '/games/mandy/leonida.exe' }
    const { store, installed } = setup({ installUpdate: () => Promise.resolve(done) })
    await store.check()
    await store.install()
    expect(installed).toHaveBeenCalledExactlyOnceWith('/games/mandy/leonida.exe', '2.2.1')
    expect(store.state).toEqual({ kind: 'up-to-date' })
  })

  test('a rejection is failed with Rust’s message', async () => {
    const { store, off } = setup({
      installUpdate: () => Promise.reject(new BackendError('install_update', 'checksum mismatch')),
    })
    await store.install()
    expect(store.state).toEqual({ kind: 'failed', message: 'checksum mismatch' })
    expect(off).toHaveBeenCalledTimes(1)
  })

  test('is refused while a game or shader run is active: the update stays on offer and a notice says why', async () => {
    i18n.setLang('en')
    const { store, installUpdate, notify } = setup({ processActive: true })
    await store.check()
    await store.install()
    expect(installUpdate).not.toHaveBeenCalled()
    expect(store.state).toEqual({ kind: 'available', info: info() })
    expect(notify).toHaveBeenCalledExactlyOnceWith({
      tone: 'warn',
      title: t('update.error.process_running'),
      key: 'update.refused',
    })
  })

  test('is refused while runtimes install: the update stays on offer and a notice says why', async () => {
    i18n.setLang('en')
    const { store, installUpdate, notify } = setup({ runtimeBusy: true })
    await store.check()
    await store.install()
    expect(installUpdate).not.toHaveBeenCalled()
    expect(store.state).toEqual({ kind: 'available', info: info() })
    expect(notify).toHaveBeenCalledExactlyOnceWith({
      tone: 'warn',
      title: t('update.error.runtime_busy'),
      key: 'update.refused',
    })
  })

  test('an install while a check runs does nothing (the check answers first)', async () => {
    let finish: (i: UpdateInfo) => void = () => undefined
    const { store, installUpdate } = setup({ checkUpdate: () => new Promise((resolve) => (finish = resolve)) })
    const checking = store.check()
    await store.install()
    expect(installUpdate).not.toHaveBeenCalled()
    expect(store.state).toEqual({ kind: 'checking' })
    finish(info())
    await checking
    expect(store.state).toEqual({ kind: 'available', info: info() })
  })

  test('a second install while installing does nothing', async () => {
    const { store, installUpdate } = setup({ installUpdate: () => new Promise(() => undefined) })
    void store.install()
    await vi.waitFor(() => expect(installUpdate).toHaveBeenCalled())
    await store.install()
    expect(installUpdate).toHaveBeenCalledTimes(1)
  })
})
