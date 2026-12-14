import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Commands } from '../backend/commands'
import type { SaveSource } from '../backend/types'
import { SavesStore } from './saves.svelte'

const SOURCE: SaveSource = {
  savesDir: 'D:/other/data/7952987A/saves',
  kind: 'folder',
  label: 'other',
  slots: 3,
  newest: 1000,
  copied: 0,
  title: null,
  auto: false,
  current: false,
}

function setup(
  over: {
    findSaves?: Commands['findSaves']
    importSaves?: Commands['importSaves']
    dataDir?: string
    gameDir?: string
  } = {},
) {
  const findSaves = vi.fn(over.findSaves ?? (() => Promise.resolve([SOURCE])))
  const importSaves = vi.fn(over.importSaves ?? (() => Promise.resolve('Imported 3 slots.')))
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
  test('imports into the data folder and returns Rust’s text', async () => {
    const { store, importSaves } = setup()
    expect(await store.import('D:/other/data')).toBe('Imported 3 slots.')
    expect(importSaves).toHaveBeenCalledWith('D:/other/data', 'C:/data')
    expect(store.results['D:/other/data']).toEqual({ text: 'Imported 3 slots.', failed: false })
    expect(store.busy).toBeNull()
  })

  test('a rejection comes back as the message, marked failed', async () => {
    const { store } = setup({ importSaves: () => Promise.reject(new BackendError('import_saves', 'game is running')) })
    expect(await store.import('D:/other/data')).toBe('game is running')
    expect(store.results['D:/other/data']).toEqual({ text: 'game is running', failed: true })
    expect(store.busy).toBeNull()
  })

  test('busy names the source while it imports', async () => {
    let finish: (s: string) => void = () => undefined
    const { store } = setup({ importSaves: () => new Promise((resolve) => (finish = resolve)) })
    const running = store.import('D:/other/data')
    expect(store.busy).toBe('D:/other/data')
    finish('ok')
    await running
    expect(store.busy).toBeNull()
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
