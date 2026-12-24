import { expect, test } from 'vitest'
import { renderSize } from './renderSize'

test('the size the game computes, to the nearest multiple of 16', () => {
  expect(renderSize('2560x1440', 'quality')).toEqual([1712, 960])
  expect(renderSize('3840x2160', 'performance')).toEqual([1920, 1088])
})

test('nothing for a size or a mode that is not known', () => {
  expect(renderSize('default', 'quality')).toBeNull()
  expect(renderSize('2560x1440', 'default')).toBeNull()
  expect(renderSize('2560x1440', 'native')).toBeNull()
})
