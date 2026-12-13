// When the launcher may animate: the single rule every animation follows.

export const IDLE_LIMIT_MS = 120_000
export const BLUR_LIMIT_MS = 30_000

export interface MotionInputs {
  reducedMotion: boolean
  visible: boolean
  minimized: boolean
  focused: boolean
  playing: boolean
  msSinceInput: number
  msSinceBlur: number
}

/** Not under reduced motion, no game running, shown, not minimised, focused (or blurred for 30 s at most), touched in the last 2 min. */
export function motionAllowed(i: MotionInputs): boolean {
  return (
    !i.reducedMotion &&
    !i.playing &&
    i.visible &&
    !i.minimized &&
    (i.focused || i.msSinceBlur <= BLUR_LIMIT_MS) &&
    i.msSinceInput <= IDLE_LIMIT_MS
  )
}
