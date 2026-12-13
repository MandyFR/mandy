// Where a select's list goes: pure maths over the button's rect, so that it can be checked without a browser.

/** What the list keeps clear of at the window's edges, in window pixels. */
export const EDGE = 16
/** The list's tallest and shortest height, in the frame's own pixels. */
export const MENU_MAX = 260
export const MENU_MIN = 140

/** The button's rect in window pixels (`getBoundingClientRect`). */
export interface Anchor {
  left: number
  top: number
  bottom: number
  width: number
}

export interface MenuPlace {
  above: boolean
  /** In the frame's own pixels (the window's, divided by the zoom): the list is a child of the zoomed frame. */
  left: number
  top: number
  bottom: number
  minWidth: number
  maxWidth: number
  maxHeight: number
}

/**
 * Places the list under the button (over it when there is little room below and more above), and keeps it inside the
 * window sideways: its right edge stays EDGE from the window's, down to a left edge at EDGE. `menuWidth` is the list's
 * measured width in window pixels (0 before it is measured: the button's width stands in).
 */
export function placeMenu(
  anchor: Anchor,
  viewport: { width: number; height: number },
  zoom: number,
  menuWidth: number,
): MenuPlace {
  const below = viewport.height - anchor.bottom - 16
  const above = below < MENU_MIN && anchor.top > below
  const room = (above ? anchor.top - 16 : below) / zoom
  const widest = Math.max(0, viewport.width - 2 * EDGE)
  const width = Math.min(Math.max(menuWidth, anchor.width), widest)
  const left = Math.max(EDGE, Math.min(anchor.left, viewport.width - EDGE - width))
  return {
    above,
    left: left / zoom,
    top: anchor.bottom / zoom + 4,
    bottom: (viewport.height - anchor.top) / zoom + 4,
    minWidth: anchor.width / zoom,
    maxWidth: widest / zoom,
    maxHeight: Math.max(MENU_MIN, Math.min(MENU_MAX, room)),
  }
}
