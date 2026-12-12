/**
 * Moves an element out of the page panel into the application frame (`.win`), or into an element of it (`target`, a
 * selector looked up inside the frame). The quick settings drawer and its veil go to the frame, to cover the top bar,
 * which a page inside the page panel (one layer below the bar) cannot; the page's notice cards go to the notice host's
 * slot, so they share its column. Where there is no frame or no such element (a test that renders the page alone, a
 * host not drawn yet) the element stays where it is.
 */
export function portal(node: HTMLElement, target?: string): { destroy(): void } {
  const frame = node.closest<HTMLElement>('.win')
  const to = target ? frame?.querySelector<HTMLElement>(target) : frame
  to?.appendChild(node)
  return {
    destroy() {
      node.remove()
    },
  }
}
