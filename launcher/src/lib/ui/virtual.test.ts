import { expect, test } from 'vitest'
import { visibleRange } from './virtual'

test('at the top: the viewport rows plus the overscan below', () => {
  expect(visibleRange(0, 360, 18, 8000, 10)).toEqual({ start: 0, end: 30 })
})

test('in the middle: overscan on both sides', () => {
  expect(visibleRange(1800, 360, 18, 8000, 10)).toEqual({ start: 90, end: 130 })
})

test('a partly visible row counts', () => {
  expect(visibleRange(9, 36, 18, 8000, 0)).toEqual({ start: 0, end: 3 })
})

test('near the bottom the end is the count', () => {
  const bottom = 8000 * 18 - 360
  expect(visibleRange(bottom, 360, 18, 8000, 10)).toEqual({ start: 7980 - 10, end: 8000 })
  expect(visibleRange(bottom + 500, 360, 18, 8000, 10).end).toBe(8000)
})

test('no rows: an empty range', () => {
  expect(visibleRange(0, 360, 18, 0, 10)).toEqual({ start: 0, end: 0 })
  expect(visibleRange(500, 360, 18, 0, 10)).toEqual({ start: 0, end: 0 })
})

test('scrolled past the end: an empty range at the end, never start above end', () => {
  const r = visibleRange(10_000_000, 360, 18, 100, 10)
  expect(r.start).toBeLessThanOrEqual(r.end)
  expect(r.end).toBe(100)
})

test('negative scroll and a bad row height are safe', () => {
  expect(visibleRange(-50, 360, 18, 100, 0)).toEqual({ start: 0, end: 20 })
  expect(visibleRange(0, 360, 0, 100, 10)).toEqual({ start: 0, end: 0 })
})
