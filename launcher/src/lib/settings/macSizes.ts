import type { GameDisplay, LaunchOptions } from '../backend/types'

/** 16:10, the shape of a MacBook's own screen below its camera (`for_macs` in leonida-game): no other size has it. */
function isForMacs(size: string): boolean {
  const [width = 0, height = 0] = size.split('x').map(Number)
  return width * 10 === height * 16
}

export interface SizesHere {
  /** Those that fill the Mac's own screen, where the game opens on it: none on a screen beside it, or on a PC. */
  own: string[]
  /** All others (on the Mac's own screen they leave black bars), and one for Macs that is chosen all the same. */
  others: string[]
}

/** The sizes to offer: those of a MacBook's shape only where the game opens on the Mac's own screen, up to its width. */
export function sizesHere(
  sizes: readonly string[],
  launch: Pick<LaunchOptions, 'gameDisplay' | 'resolution'>,
  displays: readonly GameDisplay[] | null,
): SizesHere {
  const all = displays ?? []
  // (Nobody but the game knows the last one it was on: the main one stands for it.)
  const chosen = all.find(({ id }) => id.toLowerCase() === launch.gameDisplay.toLowerCase())
  const screen = chosen ?? all.find(({ primary }) => primary)
  const width = screen?.builtin ? screen.width : 0
  const fills = (size: string): boolean => isForMacs(size) && Number(size.split('x')[0]) <= width
  return {
    own: sizes.filter(fills),
    others: sizes.filter((size) => !fills(size) && (!isForMacs(size) || size === launch.resolution)),
  }
}
