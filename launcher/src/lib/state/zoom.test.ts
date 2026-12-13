import { expect, test } from 'vitest'
import { DESIGN_HEIGHT, DESIGN_WIDTH, zoomCap, zoomFor } from './zoom'

test('auto: the design size is 1', () => {
  expect(zoomFor(1040, 700, 'auto')).toBe(1)
})

test('auto: clamped to 1.5 above, and follows the window below 0.85 (the window caps the zoom)', () => {
  expect(zoomFor(900, 620, 'auto')).toBeCloseTo(900 / 1040)
  expect(zoomFor(800, 600, 'auto')).toBeCloseTo(800 / 1040)
  expect(zoomFor(2560, 1440, 'auto')).toBe(1.5)
})

test('auto: the tighter side decides', () => {
  expect(zoomFor(2080, 770, 'auto')).toBeCloseTo(1.1)
  expect(zoomFor(1170, 1400, 'auto')).toBeCloseTo(1.125)
})

test('a number is clamped to the same range', () => {
  expect(zoomFor(2080, 1400, 2)).toBe(1.5)
  expect(zoomFor(1040, 700, 0.5)).toBe(0.85)
  expect(zoomFor(1300, 900, 1.15)).toBe(1.15)
})

test('a size that is not usable falls back to the lowest zoom, a bad number to auto', () => {
  expect(zoomFor(0, 0, 'auto')).toBe(0.85)
  expect(zoomFor(0, 0, 1.25)).toBe(0.85)
  expect(zoomFor(Number.NaN, 700, 1)).toBe(0.85)
  expect(zoomFor(1040, 700, Number.NaN)).toBe(1)
})

const SIZES: ReadonlyArray<readonly [number, number]> = [
  [820, 560],
  [865, 857],
  [1040, 700],
  [1920, 1080],
  [3840, 2160],
  [1400, 600],
  [700, 900],
]
const SETTINGS: ReadonlyArray<'auto' | number> = ['auto', 0.85, 1, 1.25, 1.5]

test('the frame (window / zoom) is never narrower or shorter than the design, for every size and setting', () => {
  for (const [w, h] of SIZES) {
    for (const setting of SETTINGS) {
      const z = zoomFor(w, h, setting)
      const label = `${w}x${h} ${String(setting)} -> ${z}`
      expect(w / z + 1e-9, label).toBeGreaterThanOrEqual(DESIGN_WIDTH)
      expect(h / z + 1e-9, label).toBeGreaterThanOrEqual(DESIGN_HEIGHT)
    }
  }
})

test('the window caps the zoom: the minimum window goes under 0.85', () => {
  expect(zoomFor(820, 560, 'auto')).toBeCloseTo(820 / 1040)
  expect(zoomFor(1040, 700, 1.5)).toBe(1)
  expect(zoomFor(1040, 1400, 1.5)).toBe(1)
})

test('results that already fit are kept', () => {
  expect(zoomFor(1040, 700, 'auto')).toBe(1)
  expect(zoomFor(1920, 1080, 'auto')).toBe(1.5)
  expect(zoomFor(1920, 1080, 1.25)).toBe(1.25)
  expect(zoomFor(3840, 2160, 1)).toBe(1)
})

test('zoomCap: what the window allows when it is less than the size chosen', () => {
  expect(zoomCap(1040, 700, 1.15)).toBe(1)
  expect(zoomCap(1300, 760, 1.3)).toBeCloseTo(760 / 700)
  expect(zoomCap(820, 560, 0.9)).toBeCloseTo(820 / 1040)
})

test('zoomCap: none when the window gives the size in full, or the size is Auto', () => {
  expect(zoomCap(1040, 700, 0.9)).toBeNull()
  expect(zoomCap(1196, 805, 1.15)).toBeNull()
  expect(zoomCap(2080, 1400, 1.3)).toBeNull()
  expect(zoomCap(820, 560, 'auto')).toBeNull()
})

test('zoomCap: a size beyond 1.5 is 1.5 first (what zoomFor would give), so a big enough window caps nothing', () => {
  expect(zoomCap(1560, 1050, 2)).toBeNull()
  expect(zoomCap(1300, 1050, 2)).toBeCloseTo(1.25)
})
