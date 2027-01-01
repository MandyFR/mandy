import type { GameDisplay, LaunchOptions } from '../backend/types'

/** The sizes made for the screens of MacBooks (`for_macs` in leonida-game). */
const OF_MACBOOKS = ['3456x2160', '3024x1890', '2304x1440', '1728x1080']

/** 16:10, the shape of a MacBook's own screen below its camera. */
function isTall(size: string): boolean {
  const [width = 0, height = 0] = size.split('x').map(Number)
  return width * 10 === height * 16
}

export interface SizesHere {
  /** Those that fill the Mac's own screen, where the game opens on it: none on a screen beside it, or on a PC. */
  own: string[]
  /** All others (on the Mac's own screen they leave black bars), and one for MacBooks that is chosen all the same. */
  others: string[]
}

/** The sizes to offer: those made for MacBooks only where the game opens on the Mac's own screen, up to its width. */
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
  const fills = (size: string): boolean => isTall(size) && Number(size.split('x')[0]) <= width
  return {
    own: sizes.filter(fills),
    others: sizes.filter((size) => !fills(size) && (!OF_MACBOOKS.includes(size) || size === launch.resolution)),
  }
}
