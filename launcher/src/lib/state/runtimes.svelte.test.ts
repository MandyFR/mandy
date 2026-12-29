import { beforeEach, describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Commands } from '../backend/commands'
import type { Dialogs } from '../backend/dialogs'
import type { Events } from '../backend/events'
import type { Package, RuntimeProgress } from '../backend/types'
import { i18n, t } from '../i18n/index.svelte'
import { testConfig } from './fixtures/testConfig'
import { RuntimesStore } from './runtimes.svelte'

function pkg(id: string, status: Package['status'] = 'Verified'): Package {
  return { id, title: id, detail: '', folder: id, status, missing: [], mismatched: [] }
}

function setup(
  over: {
    runtimeStatus?: Commands['runtimeStatus']
    installRuntimes?: Commands['installRuntimes']
    importRuntime?: Commands['importRuntime']
    picked?: string[]
    pickFiles?: Dialogs['pickFiles']
    pickFolder?: Dialogs['pickFolder']
    processActive?: boolean
    leonidaExe?: string
  } = {},
) {
  const handlers: ((p: RuntimeProgress) => void)[] = []
  const off = vi.fn()
  const events: Pick<Events, 'onRuntimeProgress'> = {
    onRuntimeProgress: (h) => {
      handlers.push(h)
      return Promise.resolve(off)
    },
  }
  const runtimeStatus = vi.fn(over.runtimeStatus ?? (() => Promise.resolve([pkg('dlss', 'Missing')])))
  const installRuntimes = vi.fn(over.installRuntimes ?? (() => Promise.resolve([pkg('dlss')])))
  const importRuntime = vi.fn(over.importRuntime ?? (() => Promise.resolve([pkg('dlss')])))
  const pickFiles = vi.fn(over.pickFiles ?? (() => Promise.resolve(over.picked ?? ['C:/dl/nvngx_dlss.dll'])))
  const pickFolder = vi.fn(over.pickFolder ?? (() => Promise.resolve(null)))
  const notify = vi.fn()
  const config = testConfig()
  if (over.leonidaExe !== undefined) config.paths.leonidaExe = over.leonidaExe
  const store = new RuntimesStore({
    commands: { runtimeStatus, installRuntimes, importRuntime },
    events,
    dialogs: { pickFiles, pickFolder },
    config: () => config,
    processActive: () => over.processActive ?? false,
    notify,
  })
  return { store, runtimeStatus, installRuntimes, importRuntime, pickFiles, pickFolder, notify, handlers, off, config }
}

beforeEach(() => i18n.setLang('en'))

describe('RuntimesStore.refresh', () => {
  test('reads the packages for leonida.exe', async () => {
    const { store, runtimeStatus } = setup()
    await store.refresh()
    expect(runtimeStatus).toHaveBeenCalledWith('C:/game/leonida.exe')
    expect(store.packages.map((p) => p.id)).toEqual(['dlss'])
    expect(store.checked).toBe(true)
  })

  test('without leonida.exe it asks nothing', async () => {
    const { store, runtimeStatus } = setup({ leonidaExe: '' })
    await store.refresh()
    expect(runtimeStatus).not.toHaveBeenCalled()
  })

  test('a rejection raises Rust’s message as an error notice and keeps the packages', async () => {
    let fail = false
    const { store, notify } = setup({
      runtimeStatus: () =>
        fail ? Promise.reject(new BackendError('runtime_status', 'unreadable')) : Promise.resolve([pkg('sdl')]),
    })
    await store.refresh()
    fail = true
    await store.refresh()
    expect(store.packages.map((p) => p.id)).toEqual(['sdl'])
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.status_failed'),
      body: 'unreadable',
    })
  })
})

describe('RuntimesStore.install', () => {
  test('id null installs everything; progress events show meanwhile and the result replaces the packages', async () => {
    let finish: (p: Package[]) => void = () => undefined
    const { store, installRuntimes, handlers, off, notify } = setup({
      installRuntimes: () => new Promise((resolve) => (finish = resolve)),
    })
    const running = store.install(null)
    await vi.waitFor(() => expect(installRuntimes).toHaveBeenCalledWith('C:/game/leonida.exe', null))
    expect(store.busy).toBe(true)
    expect(store.progress).toEqual({ id: '', message: t('runtimes.progress.preparing'), bytes: 0, total: null })
    handlers[0]?.({ id: 'dlss', message: 'Downloading', bytes: 5, total: 10 })
    expect(store.progress).toEqual({ id: 'dlss', message: 'Downloading', bytes: 5, total: 10 })
    finish([pkg('dlss'), pkg('sdl')])
    await running
    expect(store.busy).toBe(false)
    expect(store.progress).toBeNull()
    expect(store.packages.map((p) => p.id)).toEqual(['dlss', 'sdl'])
    expect(off).toHaveBeenCalledTimes(1)
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('runtimes.notice.installed') })
  })

  test('one id is passed as is', async () => {
    const { store, installRuntimes } = setup()
    await store.install('sdl')
    expect(installRuntimes).toHaveBeenCalledWith('C:/game/leonida.exe', 'sdl')
  })

  test('a failure raises Rust’s message, then reads the status again', async () => {
    const { store, notify, runtimeStatus } = setup({
      installRuntimes: () => Promise.reject(new BackendError('install_runtimes', 'hash mismatch')),
    })
    await store.install('dlss')
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.install_failed'),
      body: 'hash mismatch',
    })
    expect(runtimeStatus).toHaveBeenCalledTimes(1)
    expect(store.busy).toBe(false)
    expect(store.progress).toBeNull()
  })

  test('is ignored while busy, while a process is active, or without leonida.exe', async () => {
    const running = setup({ installRuntimes: () => new Promise(() => undefined) })
    void running.store.install('a')
    await vi.waitFor(() => expect(running.installRuntimes).toHaveBeenCalled())
    await running.store.install('b')
    expect(running.installRuntimes).toHaveBeenCalledTimes(1)

    const active = setup({ processActive: true })
    await active.store.install('a')
    expect(active.installRuntimes).not.toHaveBeenCalled()

    const none = setup({ leonidaExe: '' })
    await none.store.install('a')
    expect(none.installRuntimes).not.toHaveBeenCalled()
  })
})

describe('RuntimesStore.installMany', () => {
  test('installs the ids one after the other, showing which one, and says so once', async () => {
    const { store, installRuntimes, notify } = setup()
    const seen: string[] = []
    installRuntimes.mockImplementation((_exe, id) => {
      seen.push(`${id}|${store.progress?.message}`)
      return Promise.resolve([pkg(String(id))])
    })
    await store.installMany(['dlss', 'sdl'])
    expect(seen).toEqual([
      `dlss|${t('runtimes.progress.installing', { id: 'dlss' })}`,
      `sdl|${t('runtimes.progress.installing', { id: 'sdl' })}`,
    ])
    expect(notify).toHaveBeenCalledTimes(1)
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('runtimes.notice.all_installed') })
  })

  test('stops at the first failure', async () => {
    const { store, installRuntimes, notify } = setup({
      installRuntimes: (_exe, id) => (id === 'dlss' ? Promise.reject(new Error('boom')) : Promise.resolve([])),
    })
    await store.installMany(['dlss', 'sdl'])
    expect(installRuntimes).toHaveBeenCalledTimes(1)
    expect(notify).toHaveBeenCalledWith({ tone: 'error', title: t('runtimes.notice.install_failed'), body: 'boom' })
  })

  test('an empty list does nothing', async () => {
    const { store, installRuntimes, notify } = setup()
    await store.installMany([])
    expect(installRuntimes).not.toHaveBeenCalled()
    expect(notify).not.toHaveBeenCalled()
  })

  test('an id the backend answered without installing it is not "installed": an error notice names what is left', async () => {
    const { store, notify } = setup({
      // The backend's answer for dlss: done; for sdl: nothing to do, still missing; for fsr: other files still.
      installRuntimes: () =>
        Promise.resolve([
          { ...pkg('dlss'), title: 'DLSS' },
          { ...pkg('sdl', 'Missing'), title: 'SDL' },
          { ...pkg('fsr', 'Installed'), title: 'FSR' },
        ]),
    })
    await store.installMany(['dlss', 'sdl', 'fsr'])
    expect(notify).toHaveBeenCalledTimes(1)
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.install_failed'),
      body: 'Not installed: SDL · Files do not match their SHA-256: FSR',
    })
  })
})

describe('RuntimesStore.autoInstall (legacy autoInstallRuntimes)', () => {
  const rtx4070 = { gpu: 'NVIDIA GeForce RTX 4070' }
  /** A backend whose install verifies the package it is asked for and answers the whole list. */
  function installing(list: Package[]) {
    let packages = list
    return {
      runtimeStatus: () => Promise.resolve(packages),
      installRuntimes: (_exe: string, id: string | null) => {
        packages = packages.map((p) => (p.id === id ? { ...p, status: 'Verified' as const } : p))
        return Promise.resolve(packages)
      },
    }
  }
  const missing = () => [pkg('agility', 'Missing'), pkg('dlss', 'Missing'), pkg('mfg', 'Missing'), pkg('sdl')]

  test('once the packages are read, the missing ones this card can use install one by one, with the install notice', async () => {
    const { store, installRuntimes, notify } = setup(installing(missing()))
    await store.refresh()
    await store.autoInstall(rtx4070)
    expect(installRuntimes.mock.calls.map(([, id]) => id)).toEqual(['agility', 'dlss'])
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('runtimes.notice.all_installed') })
    expect(store.packages.find((p) => p.id === 'mfg')?.status).toBe('Missing')
  })

  test('once a session for a leonida.exe: a second call installs nothing, a new leonida.exe gets its own', async () => {
    const lists: Record<string, Package[]> = {
      'C:/game/leonida.exe': [pkg('agility', 'Missing')],
      'D:/other/leonida.exe': [pkg('sdl', 'Missing')],
    }
    const { store, installRuntimes, config } = setup({
      runtimeStatus: (exe) => Promise.resolve(lists[exe] ?? []),
      installRuntimes: (exe, id) => {
        lists[exe] = (lists[exe] ?? []).map((p) => (p.id === id ? { ...p, status: 'Verified' as const } : p))
        return Promise.resolve(lists[exe] ?? [])
      },
    })
    await store.refresh()
    await store.autoInstall(rtx4070)
    await store.autoInstall(rtx4070)
    expect(installRuntimes.mock.calls).toEqual([['C:/game/leonida.exe', 'agility']])

    config.paths.leonidaExe = 'D:/other/leonida.exe'
    // The packages read are still the other exe's: nothing until the new ones are read.
    await store.autoInstall(rtx4070)
    expect(installRuntimes).toHaveBeenCalledTimes(1)
    await store.refresh()
    await store.autoInstall(rtx4070)
    expect(installRuntimes.mock.calls.at(-1)).toEqual(['D:/other/leonida.exe', 'sdl'])
    expect(installRuntimes).toHaveBeenCalledTimes(2)
  })

  test('nothing before the packages are read, nor while a run is active; the next call after that installs', async () => {
    const over = { ...installing(missing()), processActive: true }
    const { store, installRuntimes } = setup(over)
    await store.autoInstall(rtx4070)
    expect(installRuntimes).not.toHaveBeenCalled()
    await store.refresh()
    await store.autoInstall(rtx4070)
    expect(installRuntimes).not.toHaveBeenCalled()
    over.processActive = false
    await store.autoInstall(rtx4070)
    expect(installRuntimes.mock.calls.map(([, id]) => id)).toEqual(['agility', 'dlss'])
  })

  test('a failed install is an error notice; it is not tried again by itself, and Install by hand still works', async () => {
    const { store, installRuntimes, notify } = setup({
      runtimeStatus: () => Promise.resolve([pkg('agility', 'Missing')]),
      installRuntimes: () => Promise.reject(new BackendError('install_runtimes', 'download refused')),
    })
    await store.refresh()
    await store.autoInstall(rtx4070)
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.install_failed'),
      body: 'download refused',
    })
    await store.autoInstall(rtx4070)
    expect(installRuntimes).toHaveBeenCalledTimes(1)
    expect(store.busy).toBe(false)
    await store.install(null)
    expect(installRuntimes).toHaveBeenCalledTimes(2)
  })

  test('an import’s file dialog that is open does not use up the try: the next call installs', async () => {
    let close: (files: string[]) => void = () => {}
    const { store, installRuntimes } = setup({
      ...installing(missing()),
      pickFiles: () => new Promise((resolve) => (close = resolve)),
    })
    await store.refresh()
    const importing = store.importFiles('dlss')
    await store.autoInstall(rtx4070)
    expect(installRuntimes).not.toHaveBeenCalled()
    close([])
    await importing
    await store.autoInstall(rtx4070)
    expect(installRuntimes.mock.calls.map(([, id]) => id)).toEqual(['agility', 'dlss'])
  })

  test('an auto-install put off by an import’s open dialog runs once the dialog is cancelled', async () => {
    let close: (files: string[]) => void = () => {}
    const { store, installRuntimes } = setup({
      ...installing(missing()),
      pickFiles: () => new Promise((resolve) => (close = resolve)),
    })
    await store.refresh()
    const importing = store.importFiles('dlss')
    await store.autoInstall(rtx4070)
    expect(installRuntimes).not.toHaveBeenCalled()
    close([])
    await importing
    expect(installRuntimes.mock.calls.map(([, id]) => id)).toEqual(['agility', 'dlss'])
  })

  test('an auto-install put off by an import’s open dialog runs after the import of the files chosen', async () => {
    let packages = missing()
    let close: (files: string[]) => void = () => {}
    const verify = (id: string | null) =>
      (packages = packages.map((p) => (p.id === id ? { ...p, status: 'Verified' as const } : p)))
    const order: string[] = []
    const { store, installRuntimes } = setup({
      runtimeStatus: () => Promise.resolve(packages),
      installRuntimes: (_exe, id) => {
        order.push(`install ${id}`)
        return Promise.resolve(verify(id))
      },
      importRuntime: (_exe, id) => {
        order.push(`import ${id}`)
        return Promise.resolve(verify(id))
      },
      pickFiles: () => new Promise((resolve) => (close = resolve)),
    })
    await store.refresh()
    const importing = store.importFiles('dlss')
    await store.autoInstall(rtx4070)
    close(['C:/dl/nvngx_dlss.dll'])
    await importing
    expect(order).toEqual(['import dlss', 'install agility'])
    expect(installRuntimes).toHaveBeenCalledTimes(1)
  })

  test('nothing missing: no install, no notice', async () => {
    const { store, installRuntimes, notify } = setup({ runtimeStatus: () => Promise.resolve([pkg('agility')]) })
    await store.refresh()
    await store.autoInstall(rtx4070)
    expect(installRuntimes).not.toHaveBeenCalled()
    expect(notify).not.toHaveBeenCalled()
  })
})

describe('RuntimesStore.importFiles', () => {
  test('asks for files, then imports them for the package', async () => {
    const { store, pickFiles, importRuntime, notify } = setup({ picked: ['C:/a.dll', 'C:/b.zip'] })
    await store.importFiles('dlss')
    expect(pickFiles).toHaveBeenCalledWith([
      { name: t('runtimes.import.filter'), extensions: ['dll', 'zip', 'nupkg', 'txt'] },
    ])
    expect(importRuntime).toHaveBeenCalledWith('C:/game/leonida.exe', 'dlss', ['C:/a.dll', 'C:/b.zip'])
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('runtimes.notice.imported') })
    expect(store.packages.map((p) => p.id)).toEqual(['dlss'])
  })

  test('no file chosen imports nothing', async () => {
    const { store, importRuntime, notify } = setup({ picked: [] })
    await store.importFiles('dlss')
    expect(importRuntime).not.toHaveBeenCalled()
    expect(notify).not.toHaveBeenCalled()
  })

  test('a file dialog that fails raises an error notice instead of rejecting', async () => {
    const { store, notify, importRuntime } = setup({ pickFiles: () => Promise.reject(new Error('dialog broke')) })
    await expect(store.importFiles('dlss')).resolves.toBeUndefined()
    expect(importRuntime).not.toHaveBeenCalled()
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.import_failed'),
      body: 'dialog broke',
    })
    expect(store.busy).toBe(false)
  })

  test('a failure raises Rust’s message and reads the status again', async () => {
    const { store, notify, runtimeStatus } = setup({
      importRuntime: () => Promise.reject(new BackendError('import_runtime', 'wrong file')),
    })
    await store.importFiles('dlss')
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.import_failed'),
      body: 'wrong file',
    })
    expect(runtimeStatus).toHaveBeenCalledTimes(1)
    expect(store.busy).toBe(false)
  })
})

describe('RuntimesStore.importFiles: the file dialog', () => {
  test('a second import while the file dialog is open opens no second dialog', async () => {
    const dialogs: ((files: string[]) => void)[] = []
    const { store, pickFiles, importRuntime } = setup({
      pickFiles: () => new Promise((resolve) => dialogs.push(resolve)),
    })
    const first = store.importFiles('dlss')
    const second = store.importFiles('dlss')
    await Promise.resolve()
    expect(pickFiles).toHaveBeenCalledTimes(1)
    for (const choose of dialogs) choose(['C:/dl/nvngx_dlss.dll'])
    await Promise.all([first, second])
    expect(importRuntime).toHaveBeenCalledTimes(1)
  })

  test('an install asked while the file dialog is open does nothing: the chosen files are imported', async () => {
    let choose: (files: string[]) => void = () => undefined
    const { store, installRuntimes, importRuntime } = setup({
      pickFiles: () => new Promise((resolve) => (choose = resolve)),
    })
    const importing = store.importFiles('dlss')
    await store.install(null)
    expect(installRuntimes).not.toHaveBeenCalled()
    choose(['C:/dl/nvngx_dlss.dll'])
    await importing
    expect(importRuntime).toHaveBeenCalledTimes(1)
  })

  test('once the dialog is closed with nothing chosen, a new import opens it again', async () => {
    const { store, pickFiles } = setup({ picked: [] })
    await store.importFiles('dlss')
    await store.importFiles('dlss')
    expect(pickFiles).toHaveBeenCalledTimes(2)
  })
})

describe('RuntimesStore.openFolder', () => {
  const packages = [
    { ...pkg('dlss'), title: 'DLSS', folder: 'dlss' },
    { ...pkg('sdl', 'Missing'), title: 'SDL', folder: 'sdl' },
  ]

  async function ready(over: Parameters<typeof setup>[0] = {}) {
    const made = setup({ runtimeStatus: () => Promise.resolve(packages), ...over })
    await made.store.refresh()
    return made
  }

  test('a present package opens its own folder under leonida.exe’s', async () => {
    const { store, pickFolder } = await ready()
    await store.openFolder('dlss')
    expect(pickFolder).toHaveBeenCalledTimes(1)
    expect(pickFolder).toHaveBeenCalledWith(
      'C:/game\\dlss',
      t('runtimes.folder.package_title', { name: 'DLSS', folder: 'C:/game\\dlss' }),
    )
  })

  test('a package that lies elsewhere than beside leonida.exe (on a Mac: in Mandy’s own folder) opens there', async () => {
    const fsr = { ...pkg('fsr'), title: 'FSR', folder: 'fsr', root: '/Users/x/Library/Application Support/Mandy' }
    const { store, pickFolder } = await ready({ runtimeStatus: () => Promise.resolve([fsr]) })
    expect(store.root).toBe(fsr.root)
    await store.openFolder('fsr')
    const folder = `${fsr.root}/fsr`
    expect(pickFolder).toHaveBeenCalledWith(folder, t('runtimes.folder.package_title', { name: 'FSR', folder }))
  })

  test('a missing package opens the root', async () => {
    const { store, pickFolder } = await ready()
    await store.openFolder('sdl')
    expect(pickFolder).toHaveBeenCalledWith(
      'C:/game',
      t('runtimes.folder.package_title', { name: 'SDL', folder: 'C:/game' }),
    )
  })

  test('an unknown package opens the root', async () => {
    const { store, pickFolder } = await ready()
    await store.openFolder('nope')
    expect(pickFolder).toHaveBeenCalledWith('C:/game', t('runtimes.folder.title', { folder: 'C:/game' }))
  })

  test('when the first dialog throws it tries once more at the root', async () => {
    const pickFolder = vi
      .fn<Dialogs['pickFolder']>()
      .mockRejectedValueOnce(new Error('no such folder'))
      .mockResolvedValue(null)
    const { store } = await ready({ pickFolder })
    await store.openFolder('dlss')
    expect(pickFolder.mock.calls.map((c) => c[0])).toEqual(['C:/game\\dlss', 'C:/game'])
  })

  test('when the retry throws too it gives up with the message as an error notice', async () => {
    const pickFolder = vi.fn<Dialogs['pickFolder']>().mockRejectedValue(new Error('dialog broken'))
    const { store, notify } = await ready({ pickFolder })
    await store.openFolder('dlss')
    expect(pickFolder).toHaveBeenCalledTimes(2)
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('runtimes.notice.folder_failed'),
      body: 'dialog broken',
    })
  })

  test('without leonida.exe the dialog is not opened', async () => {
    const { store, pickFolder } = setup({ leonidaExe: '' })
    await store.openFolder('dlss')
    expect(pickFolder).not.toHaveBeenCalled()
  })
})
