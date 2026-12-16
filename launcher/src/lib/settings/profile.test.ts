import { describe, expect, test } from 'vitest'
import { PICTURE_PRESET, PS5_PRO, graphicsPreset, ps5ProTooHeavy } from './profile'

describe('graphicsPreset', () => {
  const on = { [PICTURE_PRESET]: PS5_PRO }
  test('PS5 Pro is the Series X with the picture preset on', () => {
    expect(graphicsPreset({ console: 'series-x' }, on)).toBe('ps5-pro')
    expect(graphicsPreset({ console: 'series-x' }, {})).toBe('series-x')
  })
  test('on a Series S the game does not use the preset, so the row says Series S', () => {
    expect(graphicsPreset({ console: 'series-s' }, on)).toBe('series-s')
  })
})

describe('ps5ProTooHeavy', () => {
  const gb = (n: number) => ({ vramBytes: n * 2 ** 30 })
  test.each([6, 8, 10, 11])('%i GB: said', (n) => expect(ps5ProTooHeavy(gb(n))).toBe(true))
  // A 12 GB card reports a little less.
  test.each([11.7, 12, 16, 24])('%f GB: not said', (n) => expect(ps5ProTooHeavy(gb(n))).toBe(false))
  test('memory not known: not said', () => {
    expect(ps5ProTooHeavy(null)).toBe(false)
    expect(ps5ProTooHeavy({ vramBytes: 0 })).toBe(false)
  })
})
