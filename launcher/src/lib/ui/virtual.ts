// The rows a fixed-row-height list has to draw for its scroll position.

/** Rows `start` (included) to `end` (excluded): those in view plus `overscan` rows on each side. */
export function visibleRange(
  scrollTop: number,
  viewport: number,
  rowHeight: number,
  count: number,
  overscan: number,
): { start: number; end: number } {
  if (!(count > 0) || !(rowHeight > 0)) return { start: 0, end: 0 }
  const top = Math.max(0, Number.isFinite(scrollTop) ? scrollTop : 0)
  const height = Math.max(0, Number.isFinite(viewport) ? viewport : 0)
  const extra = Math.max(0, Math.floor(Number.isFinite(overscan) ? overscan : 0))
  const end = Math.min(count, Math.ceil((top + height) / rowHeight) + extra)
  const start = Math.min(end, Math.max(0, Math.floor(top / rowHeight) - extra))
  return { start, end }
}
