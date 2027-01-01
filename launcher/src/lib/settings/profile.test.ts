import { describe, expect, test } from 'vitest'
import { PICTURE_PRESET, PS5_PRO, graphicsPreset, ps5ProTooHeavy, ps5ProWrites } from './profile'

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

describe('ps5ProWrites', () => {
  const writes = (gpu: string | null) => ps5ProWrites({ gpu })
  const dlss = { upscaler: 'dlss', dlssPreset: 'default', reflex: 'boost' }
  const all = { upscaler_mode: 'quality', frame_generation: '2x', frame_rate: 'unlimited', full_reflections: 'on' }
  test.each(['NVIDIA GeForce RTX 4070 Laptop GPU', 'NVIDIA GeForce RTX 5090'])('%s: DLSS for both', (gpu) => {
    expect(writes(gpu)).toEqual({ ...all, ...dlss, frame_generator: 'dlss' })
  })
  test.each(['NVIDIA GeForce RTX 3090', 'NVIDIA GeForce RTX 2060'])('%s: DLSS, and FSR frame generation', (gpu) => {
    expect(writes(gpu)).toEqual({ ...all, ...dlss, frame_generator: 'fsr' })
  })
  test('on a Mac: MetalFX, and Mandy’s own frame generation', () => {
    expect(writes('Apple M4 Max')).toEqual({ ...all, upscaler: 'dlss', frame_generator: 'fsr' })
  })
  test.each(['AMD Radeon RX 7900 XTX', 'NVIDIA GeForce GTX 1080 Ti', 'Intel(R) Arc(TM) B580 Graphics', null])(
    '%s: FSR for both, and nothing of NVIDIA’s',
    (gpu) => expect(writes(gpu)).toEqual({ ...all, upscaler: 'fsr', frame_generator: 'fsr' }),
  )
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
