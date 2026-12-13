/**
 * Whether the game's own recommendation (`leonida.exe recommend`, the RecommendCard on PLAY) is read at start and
 * shown. Off: it proposes other settings than the launcher's own recommendations (the Settings › Upscaling callout and
 * PC Setup's preset by video memory), and only those are shown. The card and its store stay; a test turns this on to
 * check them.
 */
export const gameRecommendation = { shown: false }
