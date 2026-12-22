/**
 * A window over the whole interface: its main button takes the focus and Tab stays inside; Escape closes it (unless a
 * control used it already), and closing gives the focus back to what had it.
 */
export function modal(node: HTMLElement, onclose: () => void): { destroy(): void } {
  const before = document.activeElement
  node.querySelector<HTMLButtonElement>('.btn.primary')?.focus({ preventScroll: true })

  function onkeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return
    if (event.key === 'Escape') {
      event.preventDefault()
      onclose()
    } else if (event.key === 'Tab') {
      const buttons = [...node.querySelectorAll('button')]
      const at = buttons.findIndex((button) => button === document.activeElement)
      const next = event.shiftKey ? (at <= 0 ? buttons.length - 1 : at - 1) : (at + 1) % buttons.length
      event.preventDefault()
      buttons[next]?.focus()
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
