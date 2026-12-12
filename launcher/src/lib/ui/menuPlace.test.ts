import { describe, expect, test } from 'vitest'
import { EDGE, placeMenu, type Anchor } from './menuPlace'

const view = { width: 1000, height: 700 }
const anchor = (over: Partial<Anchor> = {}): Anchor => ({ left: 100, top: 100, bottom: 130, width: 120, ...over })

describe('placeMenu: sideways', () => {
  test('a menu that fits starts at the left edge of the button', () => {
    expect(placeMenu(anchor(), view, 1, 200).left).toBe(100)
  })

  test('a menu wider than what is left on the right is moved left, so its right edge is EDGE from the window', () => {
    const place = placeMenu(anchor({ left: 900, width: 80 }), view, 1, 300)
    expect(place.left).toBe(1000 - EDGE - 300)
  })

  test('before the menu is measured (width 0) the button’s own width is used', () => {
    const place = placeMenu(anchor({ left: 950, width: 120 }), view, 1, 0)
    expect(place.left).toBe(1000 - EDGE - 120)
  })

  test('a menu wider than the window is held at the left margin and capped to the window', () => {
    const place = placeMenu(anchor({ left: 400 }), view, 1, 5000)
    expect(place.left).toBe(EDGE)
    expect(place.maxWidth).toBe(1000 - 2 * EDGE)
  })

  test('a button that sits against the left edge keeps its place', () => {
    expect(placeMenu(anchor({ left: 4 }), view, 1, 100).left).toBe(EDGE)
  })

  test('under a zoom the offsets are in the zoomed frame’s own pixels: window pixels divided by the zoom', () => {
    const place = placeMenu(anchor({ left: 900, width: 80 }), view, 1.25, 300)
    // 300 window px wide, so its left edge goes to 1000 - 16 - 300 = 684 window px = 547.2 frame px.
    expect(place.left).toBeCloseTo(684 / 1.25)
    expect(place.minWidth).toBeCloseTo(80 / 1.25)
    expect(place.maxWidth).toBeCloseTo((1000 - 2 * EDGE) / 1.25)
  })
})

describe('placeMenu: up or down', () => {
  test('there is room below: the list opens below, its top just under the button', () => {
    const place = placeMenu(anchor(), view, 1, 100)
    expect(place.above).toBe(false)
    expect(place.top).toBe(130 + 4)
    expect(place.maxHeight).toBe(260)
  })

  test('little room below and more above: it opens above, its bottom just over the button', () => {
    const place = placeMenu(anchor({ top: 600, bottom: 630 }), view, 1, 100)
    expect(place.above).toBe(true)
    expect(place.bottom).toBe(700 - 600 + 4)
    expect(place.maxHeight).toBe(260)
  })

  test('little room on both sides: the taller side, never under 140', () => {
    const place = placeMenu(anchor({ top: 40, bottom: 70 }), { width: 1000, height: 150 }, 1, 100)
    expect(place.above).toBe(false)
    expect(place.maxHeight).toBe(140)
  })

  test('under a zoom the room is counted in frame pixels', () => {
    const place = placeMenu(anchor({ top: 100, bottom: 130 }), { width: 1000, height: 400 }, 2, 100)
    // 400 - 130 - 16 = 254 window px below = 127 frame px, under the 140 minimum.
    expect(place.maxHeight).toBe(140)
    expect(place.top).toBeCloseTo((130 + 8) / 2)
  })
})

// Measured in headless Edge on the mock launcher (a SETTINGS select; the frame zoomed through the window size): at
// 0.85, 1 and 1.5 the list's left edge equals the button's, its top is the button's bottom + 4 frame px (3.4 / 4 / 6
// window px), its width is the button's, and its height is 260 frame px (221 / 260 / 390 window px). Near the window's
// edges (the button 70 px from the right and bottom) the list's right edge was 16 window px from the window's and it
// opened above, 4 frame px over the button. The frame positions the list in its own (zoomed) pixels: offsets / zoom.
describe('placeMenu: the ends of the zoom range (0.85 and 1.5), as measured in Edge', () => {
  const frameToWindow = (px: number, zoom: number): number => px * zoom

  test.each([0.85, 1.5])('zoom %s: below the button, left edges equal, 4 frame px apart, full height', (zoom) => {
    const view = { width: 1040 * zoom, height: 700 * zoom }
    const button = { left: 816 * zoom, top: 298 * zoom, bottom: 328 * zoom, width: 150 * zoom }
    const place = placeMenu(button, view, zoom, button.width)
    expect(place.above).toBe(false)
    expect(frameToWindow(place.left, zoom)).toBeCloseTo(button.left)
    expect(frameToWindow(place.top, zoom)).toBeCloseTo(button.bottom + 4 * zoom)
    expect(frameToWindow(place.minWidth, zoom)).toBeCloseTo(button.width)
    expect(place.maxHeight).toBe(260)
  })

  test.each([0.85, 1.5])('zoom %s: against the right and bottom edges it is clamped and opens above', (zoom) => {
    const view = { width: 1040 * zoom, height: 700 * zoom }
    const button = {
      left: view.width - 70,
      top: view.height - 70,
      bottom: view.height - 70 + 30 * zoom,
      width: 150 * zoom,
    }
    const place = placeMenu(button, view, zoom, button.width)
    expect(place.above).toBe(true)
    expect(frameToWindow(place.left, zoom) + button.width).toBeCloseTo(view.width - EDGE)
    expect(frameToWindow(place.bottom, zoom)).toBeCloseTo(view.height - button.top + 4 * zoom)
  })
})
