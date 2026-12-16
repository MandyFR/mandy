import { beforeEach, describe, expect, test, vi } from 'vitest'
import { BackendError, type Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { ModProgress, ModStatus, ModsReport } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { testConfig } from './fixtures/testConfig'
import { ModsStore } from './mods.svelte'

function mod(id: string, over: Partial<ModStatus> = {}): ModStatus {
  const text = 'Sample'
  return {
    id,
    name: id.toUpperCase(),
    author: 'someone',
    kind: 'menu',
    version: 'v1',
    repo: `https://github.com/someone/${id}`,
    description: { en: text, fr: text, de: text, es: text, pt: text, ru: text },
    needs: [],
    missingNeeds: [],
    size: 10,
    pending: false,
    state: 'notInstalled',
    installedVersion: null,
    changed: [],
    ...over,
  }
}

const report = (mods: ModStatus[]): ModsReport => ({ folder: 'C:/game/mods', mods })

function setup(
  over: {
    modsStatus?: Commands['modsStatus']
    installMod?: Commands['installMod']
    removeMod?: Commands['removeMod']
    processActive?: boolean
    runtimesBusy?: boolean
    leonidaExe?: string
  } = {},
) {
  const handlers: ((p: ModProgress) => void)[] = []
  const off = vi.fn()
  const events: Pick<Events, 'onModProgress'> = {
    onModProgress: (h) => {
      handlers.push(h)
      return Promise.resolve(off)
    },
  }
  const modsStatus = vi.fn(
    over.modsStatus ?? (() => Promise.resolve(report([mod('ready'), mod('soon', { pending: true })]))),
  )
  const installMod = vi.fn(
    over.installMod ??
      (() => Promise.resolve({ report: report([mod('ready', { state: 'installed' })]), kept: [] as string[] })),
  )
  const removeMod = vi.fn(over.removeMod ?? (() => Promise.resolve({ report: report([mod('ready')]), kept: [] })))
  const openModPage = vi.fn(() => Promise.resolve())
  const notify = vi.fn()
  const config = testConfig()
  if (over.leonidaExe !== undefined) config.paths.leonidaExe = over.leonidaExe
  const store = new ModsStore({
    commands: { modsStatus, installMod, removeMod, openModPage },
    events,
    config: () => config,
    processActive: () => over.processActive ?? false,
    runtimesBusy: () => over.runtimesBusy ?? false,
    notify,
  })
  return { store, modsStatus, installMod, removeMod, openModPage, notify, handlers, off }
}

beforeEach(() => i18n.setLang('en'))

describe('ModsStore', () => {
  test('refresh reads the mods folder of the configured leonida.exe', async () => {
    const s = setup()
    await s.store.refresh()
    expect(s.modsStatus).toHaveBeenCalledWith('C:/game/leonida.exe')
    expect(s.store.report?.mods.map((m) => m.id)).toEqual(['ready', 'soon'])
  })

  test('without leonida.exe nothing is read and nothing can change', async () => {
    const s = setup({ leonidaExe: '' })
    await s.store.refresh()
    expect(s.modsStatus).not.toHaveBeenCalled()
    expect(s.store.blocked).toBe('no-exe')
  })

  test('install downloads only on request, follows its own progress and takes the new state', async () => {
    let finish: () => void = () => {}
    const s = setup({
      installMod: () =>
        new Promise((resolve) => {
          finish = () => resolve({ report: report([mod('ready', { state: 'installed' })]), kept: [] })
        }),
    })
    await s.store.refresh()
    expect(s.installMod).not.toHaveBeenCalled()
    const done = s.store.install('ready')
    await vi.waitFor(() => expect(s.handlers).toHaveLength(1))
    expect(s.store.working).toBe('ready')
    expect(s.store.blocked).toBe('busy')
    s.handlers[0]!({ id: 'other', bytes: 1, total: 2 })
    expect(s.store.progress).toBeNull()
    s.handlers[0]!({ id: 'ready', bytes: 1, total: 2 })
    expect(s.store.progress).toEqual({ id: 'ready', bytes: 1, total: 2 })
    finish()
    await done
    expect(s.installMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'ready')
    expect(s.store.report?.mods[0]?.state).toBe('installed')
    expect(s.store.working).toBeNull()
    expect(s.store.progress).toBeNull()
    expect(s.off).toHaveBeenCalled()
    expect(s.notify).toHaveBeenCalledWith({ tone: 'info', title: 'READY installed and verified.' })
  })

  test('a mod without a checked hash is never sent to the backend', async () => {
    const s = setup()
    await s.store.refresh()
    await s.store.install('soon')
    await s.store.install('unknown')
    expect(s.installMod).not.toHaveBeenCalled()
  })

  test('nothing changes while the game or a runtime install runs', async () => {
    for (const blocked of [{ processActive: true }, { runtimesBusy: true }]) {
      const s = setup(blocked)
      await s.store.refresh()
      await s.store.install('ready')
      expect(s.installMod).not.toHaveBeenCalled()
    }
  })

  test('a failed install says why and reads the folder again', async () => {
    const s = setup({ installMod: () => Promise.reject(new BackendError('install_mod', 'SHA-256 mismatch')) })
    await s.store.refresh()
    await s.store.install('ready')
    expect(s.notify).toHaveBeenCalledWith({
      tone: 'error',
      title: 'Could not install READY.',
      body: 'SHA-256 mismatch',
    })
    expect(s.modsStatus).toHaveBeenCalledTimes(2)
  })

  test('remove names the files it kept', async () => {
    const s = setup({
      modsStatus: () => Promise.resolve(report([mod('ready', { state: 'installed' })])),
      removeMod: () => Promise.resolve({ report: report([mod('ready')]), kept: ['Tool/settings.ini'] }),
    })
    await s.store.refresh()
    await s.store.remove('ready')
    expect(s.removeMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'ready')
    expect(s.notify).toHaveBeenCalledWith({
      tone: 'info',
      title: 'READY removed.',
      body: 'Kept because they changed since the install: Tool/settings.ini',
    })
  })

  test('openPage asks the backend by id only', async () => {
    const s = setup()
    await s.store.openPage('ready')
    expect(s.openModPage).toHaveBeenCalledWith('ready')
  })
})
