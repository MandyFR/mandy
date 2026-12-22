const REACHED = 'button, input, textarea, summary, [tabindex="0"]'

/**
 * A window over the whole interface: its first field, else its main button takes the focus and Tab stays inside; Escape
 * closes it (unless a control used it already), and closing gives the focus back to what had it.
 */
export function modal(node: HTMLElement, onclose: () => void): { destroy(): void } {
  const before = document.activeElement
  const first = node.querySelector<HTMLElement>('textarea, input') ?? node.querySelector<HTMLElement>('.btn.primary')
  first?.focus({ preventScroll: true })

  function onkeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return
    if (event.key === 'Escape') {
      event.preventDefault()
      onclose()
    } else if (event.key === 'Tab') {
      // Not what is greyed, nor what a closed fold holds.
      const stops = [...node.querySelectorAll<HTMLElement>(REACHED)].filter(
        (stop) => !stop.matches(':disabled') && !stop.closest('details:not([open]) > :not(summary)'),
      )
      const at = stops.findIndex((stop) => stop === document.activeElement)
      const next = event.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : (at + 1) % stops.length
      event.preventDefault()
      stops[next]?.focus()
    }
  }
  window.addEventListener('keydown', onkeydown)

  return {
    destroy() {
      window.removeEventListener('keydown', onkeydown)
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true })
    },
  }
}
