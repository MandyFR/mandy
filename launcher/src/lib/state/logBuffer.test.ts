import { describe, expect, test } from 'vitest'
import { appendCapped, categorize, MAX_LOG_LINES } from './logBuffer'

describe('appendCapped', () => {
  test('10 000 lines onto an empty buffer keep the last 8000, in order', () => {
    const added = Array.from({ length: 10_000 }, (_, i) => i)
    const out = appendCapped<number>([], added, MAX_LOG_LINES)
    expect(MAX_LOG_LINES).toBe(8000)
    expect(out).toHaveLength(8000)
    expect(out[0]).toBe(2000)
    expect(out[7999]).toBe(9999)
    expect(out.every((v, i) => v === 2000 + i)).toBe(true)
  })

  test('a small batch after a full buffer drops the oldest lines only', () => {
    const buffer = Array.from({ length: 8000 }, (_, i) => i)
    const out = appendCapped(buffer, [8000, 8001, 8002], 8000)
    expect(out).toHaveLength(8000)
    expect(out[0]).toBe(3)
    expect(out.at(-1)).toBe(8002)
  })

  test('under the cap everything is kept and the inputs are not changed', () => {
    const buffer = [1, 2]
    const added = [3]
    expect(appendCapped(buffer, added, 5)).toEqual([1, 2, 3])
    expect(buffer).toEqual([1, 2])
    expect(added).toEqual([3])
  })

  test('a 200 000-character line is kept whole', () => {
    const text = 'x'.repeat(200_000)
    const out = appendCapped([], [{ source: 'stdout', text }], MAX_LOG_LINES)
    expect(out[0]?.text).toHaveLength(200_000)
  })
})

describe('categorize', () => {
  const game = (text: string, source = 'stdout') => ({ source, text })

  test('errors: the words, any case, as whole words', () => {
    expect(categorize(game('Error loading map'), null)).toBe('errors')
    expect(categorize(game('thread panicked at main'), null)).toBe('errors')
    expect(categorize(game('shader FAILED to compile'), null)).toBe('errors')
    expect(categorize(game('unhandled Exception'), null)).toBe('errors')
    expect(categorize(game('errors are fine'), null)).toBe('game')
    expect(categorize(game('terror'), null)).toBe('game')
  })

  test('errors: a 0x code of exactly 8 hex digits', () => {
    expect(categorize(game('code 0xC0000005 at foo'), null)).toBe('errors')
    expect(categorize(game('hr=0x887A0006'), null)).toBe('errors')
    expect(categorize(game('address 0x1234'), null)).toBe('game')
  })

  test('errors come before shaders, also while the shaders run', () => {
    expect(categorize(game('PROGRESS 1/2 failed'), 'shaders')).toBe('errors')
    expect(categorize(game('DXIL failed'), null)).toBe('errors')
  })

  test('shaders: the translation prefixes', () => {
    for (const text of [
      'PROGRESS 5/10',
      'programs 5 translated of 10',
      'containers 12 (3 skipped)',
      'DXIL  x',
      'replaced 4 shaders',
    ]) {
      expect(categorize(game(text), null)).toBe('shaders')
    }
    expect(categorize(game('not PROGRESS 5/10'), null)).toBe('game')
  })

  test('shaders: any line while the shaders process runs', () => {
    expect(categorize(game('whatever'), 'shaders')).toBe('shaders')
    expect(categorize(game('whatever'), 'play')).toBe('game')
    expect(categorize(game('whatever'), 'profile')).toBe('game')
  })

  test("the launcher's own notes are 'launcher', the game's stdout and stderr are 'game'", () => {
    expect(categorize({ source: 'launcher', text: 'Starting the game' }, 'play')).toBe('launcher')
    expect(categorize({ source: 'launcher', text: 'Starting' }, null)).toBe('launcher')
    expect(categorize({ source: 'stdout', text: 'hello' }, 'play')).toBe('game')
    expect(categorize({ source: 'stderr', text: 'hello' }, 'play')).toBe('game')
  })
})
