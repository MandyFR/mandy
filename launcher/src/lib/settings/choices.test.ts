import { expect, test } from 'vitest'
import { choiceId } from './choices'

// The same samples as launcher/scripts/test_check_i18n.py: the checker and the app must agree on the id.
test('choiceId slugs the value', () => {
  expect(choiceId('upscaler', 'Native/DLAA')).toBe('setting.upscaler.choice.native_dlaa')
  expect(choiceId('k', '1.5x')).toBe('setting.k.choice.1_5x')
})

test('runs of other characters collapse to one underscore and the ends are trimmed', () => {
  expect(choiceId('k', '  2 levels -- down! ')).toBe('setting.k.choice.2_levels_down')
  expect(choiceId('k', '50%')).toBe('setting.k.choice.50')
})

test('a leading sign is spelled out so that -x and +x get different ids', () => {
  expect(choiceId('exposure', '-0.25')).toBe('setting.exposure.choice.minus_0_25')
  expect(choiceId('exposure', '+0.25')).toBe('setting.exposure.choice.plus_0_25')
  expect(choiceId('k', '-1')).toBe('setting.k.choice.minus_1')
  expect(choiceId('k', '1')).toBe('setting.k.choice.1')
  expect(choiceId('k', 'a-b')).toBe('setting.k.choice.a_b')
  expect(choiceId('k', '1+')).toBe('setting.k.choice.1')
})
