import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { ConsoleStore } from './console.svelte'

const line = (text: string, source = 'stdout') => ({ source, text })

beforeEach(() => {
  vi.useFakeTimers()
  vi.setSystemTime(new Date(2026, 11, 10, 13, 5, 9))
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('counts follow appends; launcher lines count only in all', () => {
  const store = new ConsoleStore()
  expect(store.counts).toEqual({ all: 0, game: 0, shaders: 0, errors: 0 })
  store.append([line('hello'), line('PROGRESS 1/2'), line('boom: error'), line('Starting', 'launcher')], null)
  expect(store.counts).toEqual({ all: 4, game: 1, shaders: 1, errors: 1 })
  store.append([line('more')], null)
  expect(store.counts).toEqual({ all: 5, game: 2, shaders: 1, errors: 1 })
})

test('the process kind decides shaders lines', () => {
  const store = new ConsoleStore()
  store.append([line('anything')], 'shaders')
  expect(store.counts.shaders).toBe(1)
  expect(store.lines[0]?.category).toBe('shaders')
})

test('filter = shaders shows only shaders lines; all shows everything', () => {
  const store = new ConsoleStore()
  store.append([line('hello'), line('PROGRESS 1/2'), line('DXIL x')], null)
  expect(store.filter).toBe('all')
  expect(store.visible).toHaveLength(3)
  store.filter = 'shaders'
  expect(store.visible.map((l) => l.text)).toEqual(['PROGRESS 1/2', 'DXIL x'])
  store.filter = 'game'
  expect(store.visible.map((l) => l.text)).toEqual(['hello'])
  store.filter = 'errors'
  expect(store.visible).toEqual([])
})

test('lines get increasing ids and an arrival time', () => {
  const store = new ConsoleStore()
  store.append([line('a'), line('b')], null)
  vi.setSystemTime(new Date(2026, 11, 10, 13, 5, 10))
  store.append([line('c')], null)
  const ids = store.lines.map((l) => l.id)
  expect(new Set(ids).size).toBe(3)
  expect(ids).toEqual([...ids].sort((a, b) => a - b))
  expect(store.lines[2]!.at - store.lines[0]!.at).toBe(1000)
})

test('the buffer is bounded at 8000 lines', () => {
  const store = new ConsoleStore()
  store.append(
    Array.from({ length: 9000 }, (_, i) => line(`l${i}`)),
    null,
  )
  expect(store.lines).toHaveLength(8000)
  expect(store.lines[0]?.text).toBe('l1000')
  expect(store.counts.all).toBe(8000)
})

test('clear empties the lines and the counts, and keeps the filter and follow', () => {
  const store = new ConsoleStore()
  store.filter = 'game'
  store.follow = false
  store.append([line('a')], null)
  store.clear()
  expect(store.lines).toEqual([])
  expect(store.visible).toEqual([])
  expect(store.counts).toEqual({ all: 0, game: 0, shaders: 0, errors: 0 })
  expect(store.filter).toBe('game')
  expect(store.follow).toBe(false)
})

test('follow is on by default', () => {
  expect(new ConsoleStore().follow).toBe(true)
})

test('copyVisible writes the visible lines as "HH:MM:SS source text", one per line', async () => {
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', { clipboard: { writeText } })
  const store = new ConsoleStore()
  store.append([line('hello'), line('PROGRESS 1/2'), line('Starting', 'launcher')], null)
  store.filter = 'shaders'
  await store.copyVisible()
  expect(writeText).toHaveBeenCalledWith('13:05:09 stdout PROGRESS 1/2')
  store.filter = 'all'
  await store.copyVisible()
  expect(writeText).toHaveBeenLastCalledWith(
    '13:05:09 stdout hello\n13:05:09 stdout PROGRESS 1/2\n13:05:09 launcher Starting',
  )
})
