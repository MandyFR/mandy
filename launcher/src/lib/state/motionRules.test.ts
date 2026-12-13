import { expect, test } from 'vitest'
import { motionAllowed, type MotionInputs } from './motionRules'

const base: MotionInputs = {
  reducedMotion: false,
  visible: true,
  minimized: false,
  focused: true,
  playing: false,
  msSinceInput: 0,
  msSinceBlur: 0,
}
const allowed = (over: Partial<MotionInputs>) => motionAllowed({ ...base, ...over })

test('everything quiet and fresh: allowed', () => {
  expect(allowed({})).toBe(true)
})

test('each stop reason alone forbids motion', () => {
  expect(allowed({ reducedMotion: true })).toBe(false)
  expect(allowed({ playing: true })).toBe(false)
  expect(allowed({ visible: false })).toBe(false)
  expect(allowed({ minimized: true })).toBe(false)
})

test('idle: allowed up to 120 000 ms, not after', () => {
  expect(allowed({ msSinceInput: 120_000 })).toBe(true)
  expect(allowed({ msSinceInput: 120_001 })).toBe(false)
})

test('blur: allowed up to 30 000 ms unfocused, not after; the blur time does not matter when focused', () => {
  expect(allowed({ focused: false, msSinceBlur: 30_000 })).toBe(true)
  expect(allowed({ focused: false, msSinceBlur: 30_001 })).toBe(false)
  expect(allowed({ focused: true, msSinceBlur: 999_999 })).toBe(true)
})
