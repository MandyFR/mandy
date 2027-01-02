import { beforeEach, expect, test, vi } from 'vitest'
import { sampleOffers } from '../backend/mock/mods'
import type { ModProgress, ModSource } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { ModSourcesStore, type ModSourcesDeps } from './modSources.svelte'

const MINE: ModSource = { url: 'https://example.com/list.json', name: 'Mine' }

function setup(over: Partial<ModSourcesDeps['commands']> = {}, blocked: 'running' | null = null) {
  const list: ModSource[] = []
  const commands = {
    modSources: vi.fn(() => Promise.resolve([...list])),
    addModSource: vi.fn(() => {
      list.push(MINE)
      return Promise.resolve(MINE.url)
    }),
    removeModSource: vi.fn(() => Promise.resolve([])),
    modSourceOffers: vi.fn(() => Promise.resolve(sampleOffers())),
    fetchSourceMod: vi.fn(() => Promise.resolve('C:/there/camp.zip')),
    forgetSourceMod: vi.fn(() => Promise.resolve()),
    openSourceModPage: vi.fn(() => Promise.resolve()),
    ...over,
  }
  const look = vi.fn<ModSourcesDeps['modImport']['look']>(() => Promise.resolve())
  const notify = vi.fn()
  let report: (progress: ModProgress) => void = () => {}
  const off = vi.fn()
  const store = new ModSourcesStore({
    commands,
    events: {
      onModProgress: (handler) => {
        report = handler
        return Promise.resolve(off)
      },
    },
    mods: { blocked },
    modImport: { look, asking: false },
    notify,
  })
  return { store, commands, look, notify, off, progress: (p: ModProgress) => report(p) }
}

beforeEach(() => i18n.setLang('en'))

test('the list is read without asking any source', async () => {
  const s = setup()
  await s.store.load()
  expect(s.store.list).toEqual([])
  expect(s.commands.modSourceOffers).not.toHaveBeenCalled()
})

test('a source is added, shows what it offers, and goes', async () => {
  const s = setup()
  expect(await s.store.add('example.com/list.json')).toBe(true)
  expect([s.store.open, s.store.list, s.store.offers.length]).toEqual([MINE.url, [MINE], 2])
  // What was read to add it is shown: it is not asked twice.
  expect(s.commands.modSourceOffers).toHaveBeenCalledWith(MINE.url, false)
  await s.store.show(MINE)
  expect(s.commands.modSourceOffers).toHaveBeenLastCalledWith(MINE.url, true)
  await s.store.remove(MINE)
  expect([s.store.open, s.store.list, s.store.offers]).toEqual([null, [], []])
})

test('what is downloaded is looked at like any mod the player brings, and let go of after', async () => {
  const s = setup()
  await s.store.add('x')
  const taken = s.store.take(sampleOffers()[0]!)
  await vi.waitFor(() => expect(s.store.fetching).toBe('camp'))
  s.progress({ id: 'other', bytes: 1, total: 2 })
  expect(s.store.progress).toBeNull()
  await taken
  expect(s.commands.fetchSourceMod).toHaveBeenCalledWith(MINE.url, 'camp')
  expect(s.look.mock.calls[0]![0]).toEqual(['C:/there/camp.zip'])
  expect(s.commands.forgetSourceMod).not.toHaveBeenCalled()
  s.look.mock.calls[0]![1]!()
  expect(s.commands.forgetSourceMod).toHaveBeenCalledOnce()
  expect([s.store.fetching, s.store.busy]).toEqual([null, false])
  expect(s.off).toHaveBeenCalled()
})

test('a refusal is said in the player’s words, and nothing is downloaded while a game runs', async () => {
  const no = setup({ addModSource: () => Promise.reject(new Error('[source-robots] The site')) })
  expect(await no.store.add('x')).toBe(false)
  expect(no.notify).toHaveBeenCalledWith({
    tone: 'error',
    title: 'The source was not added',
    body: 'This site asks programs not to read that address.',
  })
  const running = setup({}, 'running')
  await running.store.add('x')
  await running.store.take(sampleOffers()[0]!)
  expect(running.commands.fetchSourceMod).not.toHaveBeenCalled()
})
