import { getContext, setContext } from 'svelte'

const KEY = Symbol('settings.touch')

/** Tells the page that the player changed something: it shows "Saved" once the write has gone through (or at once). */
export type Touch = (immediate?: boolean) => void

export function provideTouch(touch: Touch): void {
  setContext(KEY, touch)
}

/** The page's `touch`; a row used outside the page (a test) gets one that does nothing. */
export function useTouch(): Touch {
  return getContext<Touch | undefined>(KEY) ?? (() => {})
}
