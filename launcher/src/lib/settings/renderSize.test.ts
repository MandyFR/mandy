import { expect, test } from 'vitest'
import { renderSize } from './renderSize'

test('the size the game computes, to the nearest multiple of 16', () => {
  expect(renderSize('2560x1440', 'quality')).toEqual([1712, 960])
  expect(renderSize('3840x2160', 'performance')).toEqual([1920, 1088])
  // XeSS takes nothing under a third, which the nearest multiple of 16 can be.
  expect(renderSize('2560x1440', 'ultra performance')).toEqual([848, 480])
  expect(renderSize('2560x1440', 'ultra performance', 'xess')).toEqual([864, 480])
  expect(renderSize('2560x1440', 'quality', 'xess')).toEqual([1712, 960])
})

test('nothing for a size or a mode that is not known', () => {
  expect(renderSize('default', 'quality')).toBeNull()
  expect(renderSize('2560x1440', 'default')).toBeNull()
  expect(renderSize('2560x1440', 'native')).toBeNull()
})
