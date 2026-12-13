import { expect, test } from 'vitest'
import { Loaded } from './loaded.svelte'

test('current is null until the first answer', async () => {
  const cell = new Loaded(() => Promise.resolve(7))
  expect(cell.current).toBeNull()
  await cell.refresh()
  expect(cell.current).toBe(7)
})

test('set replaces the value (an event pushed it)', () => {
  const cell = new Loaded<number>(() => Promise.resolve(1))
  cell.set(5)
  expect(cell.current).toBe(5)
})

test('a failed refresh keeps the previous value and does not reject', async () => {
  let fail = false
  const cell = new Loaded(() => (fail ? Promise.reject(new Error('no')) : Promise.resolve(3)))
  await cell.refresh()
  fail = true
  await expect(cell.refresh()).resolves.toBeUndefined()
  expect(cell.current).toBe(3)
})

test('an answer that arrives after a newer request is dropped', async () => {
  const resolvers: ((n: number) => void)[] = []
  const cell = new Loaded(() => new Promise<number>((resolve) => resolvers.push(resolve)))
  const first = cell.refresh()
  const second = cell.refresh()
  resolvers[1]?.(2)
  await second
  resolvers[0]?.(1)
  await first
  expect(cell.current).toBe(2)
})

test('an event that arrives while a request is out wins over its answer', async () => {
  let resolve: (n: number) => void = () => {}
  const cell = new Loaded(() => new Promise<number>((r) => (resolve = r)))
  const pending = cell.refresh()
  cell.set(9)
  resolve(1)
  await pending
  expect(cell.current).toBe(9)
})
