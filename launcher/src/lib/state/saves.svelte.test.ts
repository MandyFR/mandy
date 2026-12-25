import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Commands } from '../backend/commands'
import type { SaveSource, SavesAnswer } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { SavesStore } from './saves.svelte'

const SOURCE: SaveSource = {
  savesDir: 'D:/other/data/7952987A/saves',
  kind: 'folder',
  label: 'other',
  slots: 3,
  newest: 1000,
  copied: 0,
  bytes: 0,
  title: null,
  auto: false,
  current: false,
  dataDir: 'D:/other/data',
}

const answer = (code: SavesAnswer['code'], folder: string | null = null): SavesAnswer => ({
  code,
  folder,
  listed: true,
  detail: null,
})

function setup(
  over: {
    findSaves?: Commands['findSaves']
    importSaves?: Commands['importSaves']
    dataDir?: string
    gameDir?: string
  } = {},
) {
  const findSaves = vi.fn(over.findSaves ?? (() => Promise.resolve([SOURCE])))
  const importSaves = vi.fn(over.importSaves ?? (() => Promise.resolve(answer('imported', 'C:/kept'))))
  const dataDir = over.dataDir ?? 'C:/data'
  const gameDir = over.gameDir ?? ''
  const store = new SavesStore({ commands: { findSaves, importSaves }, dataDir: () => dataDir, gameDir: () => gameDir })
  return { store, findSaves, importSaves }
}

describe('SavesStore.find', () => {
  test('looks beside the data folder with no extra folder at first', async () => {
    const { store, findSaves } = setup()
    await store.find()
    expect(findSaves).toHaveBeenCalledWith('C:/data', null, null)
    expect(store.sources).toEqual([SOURCE])
  })

  test('the game folder is passed (VODKA keeps its saves in its data folder)', async () => {
    const { store, findSaves } = setup({ gameDir: 'F:/Game' })
    await store.find()
    expect(findSaves).toHaveBeenCalledWith('C:/data', 'F:/Game', null)
  })

  test('an extra folder is passed and remembered for the next search', async () => {
    const { store, findSaves } = setup()
    await store.find('E:/Mandy')
    await store.find()
    expect(findSaves.mock.calls).toEqual([
      ['C:/data', null, 'E:/Mandy'],
      ['C:/data', null, 'E:/Mandy'],
    ])
  })

  test('without a data folder there is nothing to look for', async () => {
    const { store, findSaves } = setup({ dataDir: '' })
    await store.find()
    expect(findSaves).not.toHaveBeenCalled()
    expect(store.sources).toEqual([])
  })

  test('a rejection keeps the sources and sets Rust’s message', async () => {
    let fail = false
    const { store } = setup({
      findSaves: () => (fail ? Promise.reject(new BackendError('find_saves', 'denied')) : Promise.resolve([SOURCE])),
    })
    await store.find()
    fail = true
    await store.find()
    expect(store.sources).toEqual([SOURCE])
    expect(store.error).toBe('denied')
  })

  test('a good search clears the error', async () => {
    let fail = true
    const { store } = setup({
      findSaves: () => (fail ? Promise.reject(new Error('denied')) : Promise.resolve([])),
    })
    await store.find()
    fail = false
    await store.find()
    expect(store.error).toBeNull()
  })
})

describe('SavesStore.look: what PLAY says of the saves', () => {
  function looking(slots: number | null) {
    const save = { slots: slots ?? 0, newest: 1000, title: null, auto: false }
    const currentSave = vi.fn(() => (slots === null ? Promise.reject(new Error('denied')) : Promise.resolve(save)))
    const findSaves = vi.fn(() => Promise.resolve([SOURCE]))
    const commands = { findSaves, importSaves: () => Promise.resolve(answer('imported')), currentSave }
    return { store: new SavesStore({ commands, dataDir: () => 'C:/data' }), currentSave, findSaves }
  }

  test('with saves of its own the disks are left alone', async () => {
    const { store, findSaves } = looking(2)
    await store.look()
    expect(store.current?.slots).toBe(2)
    expect(findSaves).not.toHaveBeenCalled()
  })

  test('without any, the others are looked for, once', async () => {
    const { store, findSaves } = looking(0)
    await store.look()
    await store.look()
    expect(store.sources).toEqual([SOURCE])
    expect(findSaves).toHaveBeenCalledTimes(1)
  })

  test('a save that cannot be read is not said to be missing', async () => {
    const { store, findSaves } = looking(null)
    await store.look()
    expect(store.current).toBeNull()
    expect(findSaves).not.toHaveBeenCalled()
  })
})

describe('SavesStore.find: stale answers and no data folder', () => {
  test('a search that answers after a newer one does not replace its sources', async () => {
    let finishOld: (s: SaveSource[]) => void = () => undefined
    const findSaves = vi
      .fn<Commands['findSaves']>()
      .mockImplementationOnce(() => new Promise((resolve) => (finishOld = resolve)))
      .mockImplementationOnce(() => Promise.resolve([]))
    const { store } = setup({ findSaves })
    const old = store.find()
    await store.find('E:/Mandy')
    finishOld([SOURCE])
    await old
    expect(store.sources).toEqual([])
  })

  test('a search that fails after a newer good one sets no error', async () => {
    let failOld: (e: unknown) => void = () => undefined
    const findSaves = vi
      .fn<Commands['findSaves']>()
      .mockImplementationOnce(() => new Promise((_, reject) => (failOld = reject)))
      .mockImplementationOnce(() => Promise.resolve([SOURCE]))
    const { store } = setup({ findSaves })
    const old = store.find()
    await store.find()
    failOld(new BackendError('find_saves', 'denied'))
    await old
    expect(store.error).toBeNull()
    expect(store.sources).toEqual([SOURCE])
  })

  test('without a data folder an old error goes with the sources', async () => {
    let dataDir = 'C:/data'
    const findSaves = vi.fn<Commands['findSaves']>(() => Promise.reject(new BackendError('find_saves', 'denied')))
    const store = new SavesStore({ commands: { findSaves, importSaves: vi.fn() }, dataDir: () => dataDir })
    await store.find()
    expect(store.error).toBe('denied')
    dataDir = ''
    await store.find()
    expect(store.sources).toEqual([])
    expect(store.error).toBeNull()
  })
})

describe('SavesStore.import', () => {
  test('imports into the data folder and says where the old saves are', async () => {
    const { store, importSaves } = setup()
    expect(await store.import('D:/other/data')).toMatch(/^Saves imported\. The ones you had are kept in C:\/kept;/)
    expect(importSaves).toHaveBeenCalledWith('D:/other/data', 'C:/data')
    expect(store.results['D:/other/data']).toMatchObject({ failed: false })
    expect(store.busy).toBeNull()
  })

  test('a rejection comes back as the message, marked failed', async () => {
    const { store } = setup({ importSaves: () => Promise.reject(new BackendError('import_saves', 'game is running')) })
    expect(await store.import('D:/other/data')).toBe('game is running')
    expect(store.results['D:/other/data']).toEqual({ text: 'game is running', failed: true })
    expect(store.busy).toBeNull()
  })

  test('a refusal is an answer: it is marked failed, and said in the window’s language', async () => {
    i18n.setLang('fr')
    for (const [code, said] of [
      ['gameRuns', /^Ferme d’abord le jeu/],
      ['held', /antivirus/],
      ['noStory', /D:\/empty/],
    ] as const) {
      const { store } = setup({ importSaves: () => Promise.resolve(answer(code, 'D:/empty')) })
      expect(await store.import('D:/other/data')).toMatch(said)
      expect(store.results['D:/other/data']!.failed).toBe(true)
      expect(store.busy).toBeNull()
    }
    i18n.setLang('en')
  })

  test('busy names the source while it imports', async () => {
    let finish: (done: SavesAnswer) => void = () => undefined
    const { store } = setup({ importSaves: () => new Promise((resolve) => (finish = resolve)) })
    const running = store.import('D:/other/data')
    expect(store.busy).toBe('D:/other/data')
    finish(answer('imported'))
    await running
    expect(store.busy).toBeNull()
  })
})

describe('SavesStore.use', () => {
  const useSetup = (over: { usable?: Commands['usableSaveFolder']; refused?: string | null } = {}) => {
    const usableSaveFolder = vi.fn(over.usable ?? (() => Promise.resolve(answer('usable', 'D:/other/data'))))
    const setDataDir = vi.fn(() => Promise.resolve(over.refused ?? null))
    const importSaves = vi.fn<Commands['importSaves']>()
    const store = new SavesStore({
      commands: { findSaves: () => Promise.resolve([SOURCE]), importSaves, usableSaveFolder },
      dataDir: () => 'C:/data',
      setDataDir,
    })
    return { store, usableSaveFolder, setDataDir, importSaves }
  }

  test('changes the setting to the folder the backend allows, and copies nothing', async () => {
    const { store, usableSaveFolder, setDataDir, importSaves } = useSetup()
    await store.use(SOURCE.savesDir)
    expect(usableSaveFolder).toHaveBeenCalledWith(SOURCE.savesDir, 'C:/data')
    expect(setDataDir).toHaveBeenCalledExactlyOnceWith('D:/other/data')
    expect(importSaves).not.toHaveBeenCalled()
    expect(store.results[SOURCE.savesDir]).toEqual({ text: 'Mandy now uses D:/other/data.', failed: false })
    expect(store.busy).toBeNull()
  })

  test('a folder the backend refuses leaves the setting as it is, and says why', async () => {
    const { store, setDataDir } = useSetup({
      usable: () => Promise.reject(new Error('Mandy cannot write in D:/other')),
    })
    await store.use(SOURCE.savesDir)
    expect(setDataDir).not.toHaveBeenCalled()
    expect(store.results[SOURCE.savesDir]).toEqual({ text: 'Mandy cannot write in D:/other', failed: true })
    expect(store.busy).toBeNull()
  })

  test('a setting that is refused is not said to be used', async () => {
    const { store } = useSetup({ refused: 'This drive does not exist' })
    await store.use(SOURCE.savesDir)
    expect(store.results[SOURCE.savesDir]).toEqual({ text: 'This drive does not exist', failed: true })
  })
})

describe('SavesStore.current', () => {
  test('is read with each search, beside the sources', async () => {
    const now = { slots: 2, newest: 1000, title: 'Chapter', auto: true }
    const currentSave = vi.fn<Commands['currentSave']>(() => Promise.resolve(now))
    const findSaves = vi.fn<Commands['findSaves']>(() => Promise.resolve([SOURCE]))
    const store = new SavesStore({
      commands: { findSaves, importSaves: vi.fn(), currentSave },
      dataDir: () => 'C:/data',
    })
    expect(store.current).toBeNull()
    await store.find()
    expect(currentSave).toHaveBeenCalledWith('C:/data')
    expect(store.current).toEqual(now)
  })

  test('a failed read leaves it null and the sources still come', async () => {
    const currentSave = vi.fn<Commands['currentSave']>(() => Promise.reject(new Error('denied')))
    const findSaves = vi.fn<Commands['findSaves']>(() => Promise.resolve([SOURCE]))
    const store = new SavesStore({
      commands: { findSaves, importSaves: vi.fn(), currentSave },
      dataDir: () => 'C:/data',
    })
    await store.find()
    expect(store.current).toBeNull()
    expect(store.sources).toEqual([SOURCE])
  })
})
