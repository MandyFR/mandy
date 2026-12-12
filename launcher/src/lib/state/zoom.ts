// The UI zoom: the window's size against the design size, within the range the layout was drawn for.

export const DESIGN_WIDTH = 1040
export const DESIGN_HEIGHT = 700
export const ZOOM_MIN = 0.85
export const ZOOM_MAX = 1.5

const clamp = (v: number): number => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v))

/**
 * The zoom the frame is drawn at. The choice (`auto` fits the window to the design; a number is the player's own) is
 * clamped to 0.85..1.5, then capped by the window: never above `width / 1040` or `height / 700`, so the frame
 * (`window / zoom`) is never narrower or shorter than the 1040 x 700 design and no page overlaps its own columns.
 * The cap wins over the 0.85 floor: the 820 x 560 minimum window gets 0.79, and a manual scale only takes full
 * effect when the window is large enough for it.
 */
export function zoomFor(width: number, height: number, setting: number | 'auto'): number {
  const fit = Math.min(width / DESIGN_WIDTH, height / DESIGN_HEIGHT)
  if (!Number.isFinite(fit) || fit <= 0) return ZOOM_MIN
  const chosen = setting !== 'auto' && Number.isFinite(setting) ? clamp(setting) : clamp(fit)
  return Math.min(chosen, fit)
}

/**
 * The zoom the window allows when it is less than the size the player chose (so SETTINGS can say why 150 % looks like
 * 100 %); null when the choice applies in full, or is `auto`.
 */
export function zoomCap(width: number, height: number, setting: number | 'auto'): number | null {
  if (setting === 'auto' || !Number.isFinite(setting)) return null
  const zoom = zoomFor(width, height, setting)
  return zoom < clamp(setting) ? zoom : null
}
