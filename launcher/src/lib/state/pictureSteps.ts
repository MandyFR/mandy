import type { GameDisplay, LaunchOptions, Values } from '../backend/types'
import { renderSize } from '../settings/renderSize'

export type Size = [width: number, height: number]

export interface PictureSteps {
  /** What the game computes. */
  game: Size
  /** What the upscaler makes of it; the same where there is none. */
  made: Size
  /** What it covers on the screen the game opens on; null where that is not known. */
  screen: Size | null
  /** That screen itself. */
  whole: Size | null
  /** Pictures a second the game is held to, and with the generated ones; null: it is held to none. */
  fps: { game: number; shown: number } | null
}

function sizeOf(text: string): Size | null {
  const size = /^(\d+)x(\d+)$/.exec(text)
  return size ? [Number(size[1]), Number(size[2])] : null
}

/** `size` as large as it goes into `room`, its shape kept. */
function within(size: Size, room: Size): Size {
  const by = Math.min(room[0] / size[0], room[1] / size[1])
  return [Math.round(size[0] * by), Math.round(size[1] * by)]
}

/** The size a Mac's own screen gets where none is chosen (`macs_own_size` in leonida-game). */
function macsOwn(screen: GameDisplay | undefined): Size | null {
  if (!screen?.builtin) return null
  return screen.width >= 2304 ? [2304, 1440] : screen.width >= 1728 ? [1728, 1080] : null
}

/** From the game's picture to the one on the screen, by the settings of the next start (on a Mac); null: a size is not known. */
export function pictureSteps(
  launch: Pick<LaunchOptions, 'gameDisplay' | 'resolution'>,
  values: Values,
  displays: readonly GameDisplay[] | null,
): PictureSteps | null {
  const all = displays ?? []
  const screen =
    all.find(({ id }) => id.toLowerCase() === launch.gameDisplay.toLowerCase()) ?? all.find((d) => d.primary)
  const made = sizeOf(launch.resolution) ?? macsOwn(screen)
  if (!made) return null
  const mode = values.upscaler_mode ?? 'default'
  const scaled = values.upscaler !== 'off' && mode !== 'native'
  const game = scaled ? renderSize(made.join('x'), mode === 'default' ? 'performance' : mode) : made
  if (!game) return null
  const cap = values.frame_rate ?? 'default'
  const held = cap === 'default' ? 30 : Number(cap)
  const times = Number(/^(\d)x$/.exec(values.frame_generation ?? '')?.[1] ?? 1)
  const whole: Size | null = screen ? [screen.width, screen.height] : null
  return {
    game,
    made,
    whole,
    screen: whole && within(made, whole),
    fps: Number.isFinite(held) && held > 0 ? { game: held, shown: held * times } : null,
  }
}
