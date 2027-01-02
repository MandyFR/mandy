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
    licence: 'MIT',
    pitch: { en: text, fr: text, de: text, es: text, pt: text, ru: text },
    description: { en: text, fr: text, de: text, es: text, pt: text, ru: text },
    key: null,
    clashes: [],
    latest: null,
    tried: null,
    waits: null,
    needs: [],
    needsMods: [],
    missingNeeds: [],
    missingMods: [],
    size: 10,
    pending: false,
    state: 'notInstalled',
    installedVersion: null,
    changed: [],
    files: [],
    off: false,
    parts: [],
    ...over,
  }
}

const report = (mods: ModStatus[]): ModsReport => ({
  folder: 'C:/game/mods',
  mods,
  imported: [],
  others: [],
  profiles: { active: 'Default', saved: ['Photos'], pending: false },
  history: { undo: null, versions: [], bytes: 0, most: 1 },
  settings: [],
  recovery: { failed: false, last: null, good: null },
  order: { rows: [], first: [], hosted: [], own: false },
})

function setup(
  over: {
    modsStatus?: Commands['modsStatus']
    installMod?: Commands['installMod']
    removeMod?: Commands['removeMod']
    importMod?: Commands['importMod']
    adoptMod?: Commands['adoptMod']
    checkModRelease?: Commands['checkModRelease']
    modProfile?: Commands['modProfile']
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
  const importMod = vi.fn(over.importMod ?? (() => Promise.resolve({ report: report([]), kept: [] as string[] })))
  const adoptMod = vi.fn(over.adoptMod ?? (() => Promise.resolve({ report: report([]), kept: [] as string[] })))
  const openModPage = vi.fn(() => Promise.resolve())
  const checkModRelease = vi.fn(over.checkModRelease ?? (() => Promise.resolve({ tag: 'v2', newer: true })))
  const switchMods = vi.fn((_exe: string, _files: string[], on: boolean) =>
    Promise.resolve({ report: report([mod('ready', { state: 'installed', files: ['a.dll'], off: !on })]), kept: [] }),
  )
  const modProfile = vi.fn(over.modProfile ?? (() => Promise.resolve({ report: report([mod('ready')]), kept: [] })))
  const answer = () => Promise.resolve({ report: report([mod('ready')]), kept: [] as string[] })
  const [undoModChange, modVersionBack, clearModHistory] = [vi.fn(answer), vi.fn(answer), vi.fn(answer)]
  const [modSettings, saveModSettings] = [vi.fn(() => Promise.resolve([])), vi.fn(answer)]
  const changes = { added: [], replaced: ['a.dll'], kept: [], removed: [], digest: 'seen' }
  const modChanges = vi.fn(() => Promise.resolve(changes))
  const forgetModChanges = vi.fn(() => Promise.resolve())
  const notify = vi.fn()
  const config = testConfig()
  if (over.leonidaExe !== undefined) config.paths.leonidaExe = over.leonidaExe
  const store = new ModsStore({
    commands: {
      modsStatus,
      installMod,
      removeMod,
      importMod,
      adoptMod,
      openModPage,
      checkModRelease,
      switchMods,
      modProfile,
      modChanges,
      forgetModChanges,
      saveModOrder: vi.fn(answer),
      backToGoodMods: vi.fn(answer),
      modsFailureSeen: vi.fn(() => Promise.resolve()),
      modSettings,
      saveModSettings,
      undoModChange,
      modVersionBack,
      clearModHistory,
    },
    events,
    config: () => config,
    processActive: () => over.processActive ?? false,
    runtimesBusy: () => over.runtimesBusy ?? false,
    notify,
  })
  return {
    store,
    modsStatus,
    installMod,
    modChanges,
    forgetModChanges,
    removeMod,
    importMod,
    adoptMod,
    openModPage,
    checkModRelease,
    switchMods,
    modProfile,
    notify,
    handlers,
    off,
  }
}

beforeEach(() => i18n.setLang('en'))

describe('ModsStore', () => {
  test('refresh reads the mods folder of the configured leonida.exe', async () => {
    const s = setup()
    await s.store.refresh()
    expect(s.modsStatus).toHaveBeenCalledWith('C:/game/leonida.exe')
    expect(s.store.report?.mods.map((m) => m.id)).toEqual(['ready', 'soon'])
  })

  test('an import says what stayed because it was changed; one that is no longer what was shown says so', async () => {
    const s = setup({ importMod: () => Promise.resolve({ report: report([]), kept: ['Tool/mine.dds'] }) })
    expect(await s.store.import('Tool', 'abc')).toBe(true)
    expect(s.importMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'abc')
    const body = 'Kept because they changed since the install: Tool/mine.dds'
    expect(s.notify).toHaveBeenLastCalledWith({ tone: 'info', title: 'Tool imported.', body })

    const refused = () => Promise.reject(new BackendError('import_mod', '[mod-changed] This is no longer'))
    const t = setup({ importMod: refused })
    expect(await t.store.import('Tool', 'abc')).toBe(false)
    expect(t.notify.mock.lastCall![0]).toMatchObject({ tone: 'error', title: 'Tool was not imported.' })
    expect(t.notify.mock.lastCall![0].body).toMatch(/^The file or the mods folder changed/)
    // What is in the folder now is read again.
    expect(t.modsStatus).toHaveBeenCalledOnce()
  })

  test('an imported mod is removed by its id, as the others are; one put there by hand is handed over', async () => {
    const imported = { id: 'import-tool', name: 'Tool', version: '', from: 'Tool.zip', size: 1, files: ['Tool.dll'] }
    const rest = { off: false, changed: [], needs: [], missingNeeds: [], parts: [] }
    const s = setup({
      modsStatus: () => Promise.resolve({ ...report([]), imported: [{ ...imported, ...rest }] }),
    })
    await s.store.refresh()
    await s.store.remove('import-tool')
    expect(s.removeMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'import-tool')
    expect(s.notify.mock.lastCall![0]).toMatchObject({ tone: 'info', title: 'Tool removed.' })
    await s.store.adopt('Mine.dll', ['Mine.dll'])
    expect(s.adoptMod).toHaveBeenCalledWith('C:/game/leonida.exe', ['Mine.dll'])
    expect(s.notify.mock.lastCall![0]).toMatchObject({ title: 'The launcher now looks after Mine.dll.' })
  })

  test('without leonida.exe nothing is read and nothing can change', async () => {
    const s = setup({ leonidaExe: '' })
    await s.store.refresh()
    expect(s.modsStatus).not.toHaveBeenCalled()
    expect(s.store.blocked).toBe('no-exe')
  })

  test('over one that is there, nothing is installed before the player saw what changes and said yes', async () => {
    const there = mod('ready', { state: 'update', installedVersion: 'v0' })
    const s = setup({ modsStatus: () => Promise.resolve(report([there])) })
    await s.store.refresh()
    for (const yes of [false, true]) {
      const done = s.store.install('ready')
      await vi.waitFor(() => expect(s.store.preview?.changes.replaced).toEqual(['a.dll']))
      expect(s.store.blocked).toBeNull()
      expect(s.installMod).not.toHaveBeenCalled()
      expect(await s.store.install('ready'), 'one question at a time').toBe(false)
      s.store.answer(yes)
      expect(await done).toBe(yes)
      expect(s.store.preview).toBeNull()
    }
    expect(s.forgetModChanges).toHaveBeenCalledTimes(1)
    expect(s.installMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'ready', 'seen')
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
    expect(s.installMod).toHaveBeenCalledWith('C:/game/leonida.exe', 'ready', null)
    expect(s.modChanges, 'nothing is there that it would change').not.toHaveBeenCalled()
    expect(s.store.report?.mods[0]?.state).toBe('installed')
    expect(s.store.working).toBeNull()
    expect(s.store.progress).toBeNull()
    expect(s.off).toHaveBeenCalled()
    expect(s.notify).toHaveBeenCalledWith({ tone: 'info', title: 'READY installed and verified.' })
  })

  test('a mod without a checked hash is never sent to the backend', async () => {
    const s = setup()
    await s.store.refresh()
    expect(await s.store.install('soon')).toBe(false)
    expect(await s.store.install('unknown')).toBe(false)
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

  test('no internet, or a game this launcher did not start, is said in the player’s language', async () => {
    const said = async (message: string) => {
      const s = setup({ installMod: () => Promise.reject(new BackendError('install_mod', message)) })
      await s.store.refresh()
      expect(await s.store.install('ready')).toBe(false)
      return (s.notify.mock.lastCall![0] as { body: string }).body
    }
    i18n.setLang('fr')
    expect(await said('[offline] Nobody answers: Downloading ready.zip: error sending request')).toMatch(
      /^Pas d’internet/,
    )
    expect(await said('[game-running] Close the game first: it holds the mods it loaded.')).toMatch(
      /^Ferme d’abord le jeu/,
    )
    i18n.setLang('en')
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

describe('a mod’s latest release', () => {
  test('is asked of that mod’s page alone, on the player’s click', async () => {
    const { store, checkModRelease } = setup()
    await store.refresh()
    expect(checkModRelease).not.toHaveBeenCalled()
    const asked = store.checkRelease('ready')
    expect(store.release('ready')).toBe('checking')
    // A second click meanwhile asks nothing more.
    await store.checkRelease('ready')
    await asked
    expect(checkModRelease.mock.calls).toEqual([[testConfig().paths.leonidaExe, 'ready']])
    expect(store.release('ready')).toEqual({ tag: 'v2', newer: true })
    expect(store.release('soon')).toBeNull()
  })

  test('that cannot be read is said, and can be asked again', async () => {
    const { store, notify } = setup({ checkModRelease: () => Promise.reject('Too many requests. Try again later.') })
    await store.refresh()
    i18n.setLang('fr')
    await store.checkRelease('ready')
    i18n.setLang('en')
    expect(store.release('ready')).toBeNull()
    expect(notify.mock.lastCall![0]).toMatchObject({ tone: 'error', body: 'Trop de demandes. Réessaie plus tard.' })
  })
})

describe('mods on and off', () => {
  test('a switch says nothing when it is done, and nothing is switched while the game runs', async () => {
    const { store, switchMods, notify } = setup()
    await store.refresh()
    await store.toggle(['a.dll'], false)
    expect(switchMods.mock.calls).toEqual([[testConfig().paths.leonidaExe, ['a.dll'], false]])
    expect(store.report!.mods[0]!.off).toBe(true)
    expect(notify).not.toHaveBeenCalled()

    const playing = setup({ processActive: true })
    await playing.store.refresh()
    await playing.store.toggle(['a.dll'], false)
    expect(playing.switchMods).not.toHaveBeenCalled()
  })

  test('a profile is changed from the one the page shows; a refusal is said in the language', async () => {
    const { store, modProfile } = setup()
    expect(await store.profile({ kind: 'delete' })).toBe(false)
    await store.refresh()
    expect(await store.profile({ kind: 'select', name: 'Photos' })).toBe(true)
    expect(modProfile.mock.calls).toEqual([
      [testConfig().paths.leonidaExe, { kind: 'select', name: 'Photos' }, 'Default'],
    ])

    const taken = setup({ modProfile: () => Promise.reject('There is already a profile of that name.') })
    await taken.store.refresh()
    i18n.setLang('fr')
    expect(await taken.store.profile({ kind: 'create', name: 'photos' })).toBe(false)
    i18n.setLang('en')
    expect(taken.notify.mock.lastCall![0]).toMatchObject({ tone: 'error', body: 'Un profil porte déjà ce nom.' })
  })
})
