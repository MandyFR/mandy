// The intro's two timers. The CSS animations of Intro.svelte use the same values through the tokens
// `--dur-intro` and `--dur-intro-ui-delay` (intro.test.ts keeps both sides equal).

/** The logo reveal of the scene lasts this long, then the intro is over. */
export const INTRO_MS = 2300
/** The top bar, headline and PLAY come in this long after the start, during the reveal. */
export const UI_IN_MS = 1350
