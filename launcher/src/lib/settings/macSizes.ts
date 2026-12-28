import type { GameDisplay, LaunchOptions } from '../backend/types'

/** 16:10, the shape of a MacBook's own screen below its camera (`for_macs` in leonida-game): no other size has it. */
function isForMacs(size: string): boolean {
  const [width = 0, height = 0] = size.split('x').map(Number)
  return width * 10 === height * 16
}

/**
 * The sizes to offer: those of a MacBook's shape only where the game opens on the Mac's own screen, up to its width. On a
 * screen beside it, and on a PC, they are left out. The one that is chosen stays.
 */
export function sizesHere(
  sizes: readonly string[],
  launch: Pick<LaunchOptions, 'gameDisplay' | 'resolution'>,
  displays: readonly GameDisplay[] | null,
): string[] {
  const all = displays ?? []
  // (Nobody but the game knows the last one it was on: the main one stands for it.)
  const chosen = all.find(({ id }) => id.toLowerCase() === launch.gameDisplay.toLowerCase())
  const screen = chosen ?? all.find(({ primary }) => primary)
  const own = screen?.builtin ? screen.width : 0
  return sizes.filter((size) => !isForMacs(size) || size === launch.resolution || Number(size.split('x')[0]) <= own)
}
