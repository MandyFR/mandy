import { describe, expect, test } from 'vitest'
import { SETUP_SEEN_KEY, takeFirstSetupVisit } from './setupSeen'

/** A storage of its own: what was set, read back. */
function memory(
  start: Record<string, string> = {},
): Pick<Storage, 'getItem' | 'setItem'> & { data: Record<string, string> } {
  const data = { ...start }
  return {
    data,
    getItem: (key) => data[key] ?? null,
    setItem: (key, value) => {
      data[key] = value
    },
  }
}

describe('takeFirstSetupVisit', () => {
  test('the first time on this PC: PC SETUP is to be opened, and it is noted with the key the previous launcher used', () => {
    const storage = memory()
    expect(takeFirstSetupVisit(storage)).toBe(true)
    expect(storage.data).toEqual({ 'mandy.setupSeen': '1' })
    expect(SETUP_SEEN_KEY).toBe('mandy.setupSeen')
  })

  test('only once: the next time, and after the previous launcher opened it, it stays shut', () => {
    const storage = memory()
    takeFirstSetupVisit(storage)
    expect(takeFirstSetupVisit(storage)).toBe(false)
    expect(takeFirstSetupVisit(memory({ 'mandy.setupSeen': '1' }))).toBe(false)
  })

  test('a storage that cannot be read or written opens nothing', () => {
    const broken: Pick<Storage, 'getItem' | 'setItem'> = {
      getItem: () => {
        throw new Error('denied')
      },
      setItem: () => {
        throw new Error('denied')
      },
    }
    expect(takeFirstSetupVisit(broken)).toBe(false)
  })
})
