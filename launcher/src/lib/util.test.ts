import { describe, expect, test } from 'vitest'
import { clock, messageOf } from './util'

describe('messageOf: the text of what a promise rejected with or a call threw', () => {
  test('a string is the text', () => {
    expect(messageOf('Access refused')).toBe('Access refused')
    expect(messageOf('')).toBe('')
  })

  test('an Error (or a subclass) gives its message', () => {
    expect(messageOf(new Error('disk full'))).toBe('disk full')
    expect(messageOf(new TypeError('not a function'))).toBe('not a function')
    class BackendLike extends Error {}
    expect(messageOf(new BackendLike('refused'))).toBe('refused')
  })

  test('anything else goes through String()', () => {
    expect(messageOf(42)).toBe('42')
    expect(messageOf(null)).toBe('null')
    expect(messageOf(undefined)).toBe('undefined')
    expect(messageOf({ toString: () => 'custom' })).toBe('custom')
    expect(messageOf({})).toBe('[object Object]')
  })
})

describe('clock: HH:MM:SS of a time, in local time', () => {
  test('each part on two digits', () => {
    expect(clock(new Date(2026, 11, 11, 7, 5, 9).getTime())).toBe('07:05:09')
    expect(clock(new Date(2026, 11, 11, 23, 59, 59, 999).getTime())).toBe('23:59:59')
    expect(clock(new Date(2026, 11, 11, 0, 0, 0).getTime())).toBe('00:00:00')
  })
})
