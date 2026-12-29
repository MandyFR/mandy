/** The keys that move the focus. */
const MOVES = new Set(['Tab', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'])

/**
 * Marks the document (`data-keys`) while the player goes about with the keyboard: only then is the focused control
 * ringed (base.css). The webview's own `:focus-visible` goes by any key at all, and by who gives the focus: a button
 * pressed with the mouse had a white ring once the focus was handed to it, or after Alt+Tab to the game and back.
 */
export function watchKeys(): () => void {
  const root = document.documentElement
  const onkeydown = (event: KeyboardEvent): void => {
    if (MOVES.has(event.key) && !event.altKey && !event.metaKey && !event.ctrlKey) root.setAttribute('data-keys', '')
  }
  const onpointerdown = (): void => root.removeAttribute('data-keys')
  // (In the capture phase: a control may keep the event to itself.)
  document.addEventListener('keydown', onkeydown, true)
  document.addEventListener('pointerdown', onpointerdown, true)
  return () => {
    document.removeEventListener('keydown', onkeydown, true)
    document.removeEventListener('pointerdown', onpointerdown, true)
    root.removeAttribute('data-keys')
  }
}
