// The PLAY page's one-off motion (INVENTORY 1.7, 2.4), run with the Web Animations API when `motion.animate` is true.
// Easing curves are the tokens' (`--ease-out`, `--ease-io`); a script cannot read a custom property cheaply, so the
// values are written here once.

export const EASE_OUT = 'cubic-bezier(0.23, 1, 0.32, 1)'
export const EASE_IO = 'cubic-bezier(0.77, 0, 0.175, 1)'

/** A headline word rises from below its line: 860 ms, the first after 60 ms, then 80 ms apart. */
export const WORD_RISE_MS = 860
export const WORD_RISE_DELAY_MS = 60
export const WORD_RISE_STEP_MS = 80

/** "(Not)" collapses into nothing before "Ready" takes its place. */
export const NOT_COLLAPSE_MS = 820

/** The PLAY button block (or the first-run panel) comes in 120 ms after the interface does, for 650 ms. */
export const CTA_IN_MS = 650
export const CTA_IN_DELAY_MS = 120

/**
 * The state of the page panel the pages share: the intro hides it (`wait`), then shows it (`enter`), then it is plain
 * (`none`). `unknown` is the moment before the page has found its panel: nothing animates yet.
 */
export type PanelPhase = 'unknown' | 'wait' | 'enter' | 'none'

/** Whether an element can be animated (jsdom cannot). */
export function canAnimate(el: Element | null | undefined): el is Element {
  return !!el && typeof el.animate === 'function'
}
