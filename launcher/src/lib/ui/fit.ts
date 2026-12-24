/** Under this share of its size a text is hard to read: it is cut with an ellipsis instead. */
const SMALLEST = 0.78

/**
 * Draws a one-line text smaller when it does not fit its box ("Производительность"), down to `SMALLEST`: its font size
 * is multiplied by `--fit`. `text` is what it says; a new one is measured again, as is a new width.
 */
export function fit(node: HTMLElement, text: string): { update(text: string): void; destroy(): void } {
  function measure(): void {
    node.style.removeProperty('--fit')
    const [room, natural] = [node.clientWidth, node.scrollWidth]
    if (room <= 0 || natural <= room) return
    // One pixel more: the two widths are rounded.
    node.style.setProperty('--fit', String(Math.max(SMALLEST, Math.floor((room / (natural + 1)) * 100) / 100)))
  }

  function show(now: string): void {
    // The whole text on hover, for the one that is cut all the same.
    node.title = now
    measure()
  }

  show(text)
  // The fonts arrive after the first layout and change the widths.
  if (typeof document.fonts?.ready?.then === 'function') void document.fonts.ready.then(measure)
  let width = node.clientWidth
  const observer =
    typeof ResizeObserver === 'function'
      ? new ResizeObserver(() => {
          if (node.clientWidth === width) return
          width = node.clientWidth
          measure()
        })
      : undefined
  observer?.observe(node)
  return { update: show, destroy: () => observer?.disconnect() }
}
