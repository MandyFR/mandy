/** Where the window keeps the interface size between starts (the legacy launcher's key). */
export const UI_SCALE_KEY = 'mandy.uiScale'

function read(): 'auto' | number {
  try {
    const stored = Number(localStorage.getItem(UI_SCALE_KEY))
    return Number.isFinite(stored) && stored > 0 ? stored : 'auto'
  } catch {
    return 'auto'
  }
}

/** The interface size the player chose: `auto` fits the window; a number is the zoom itself.
 * `zoomFor` clamps it to 0.85..1.5 and the window caps it: the zoom never exceeds what fits the 1040 x 700 design in
 * the window, so the number only takes full effect when the window is large enough. */
export class UiScale {
  #setting = $state<'auto' | number>(read())

  get setting(): 'auto' | number {
    return this.#setting
  }

  set(value: 'auto' | number): void {
    this.#setting = value
    try {
      localStorage.setItem(UI_SCALE_KEY, String(value))
    } catch {
      // The storage can be unavailable: the choice still applies for this page load.
    }
  }
}
