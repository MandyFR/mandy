import type { Hardware, LaunchOptions, Values } from '../backend/types'
import { hasDlss, isApple, isRtx40or50, settingValue } from './rules'

/** settings.ini's key of the picture preset (settings.rs `PICTURE_PRESET`). */
export const PICTURE_PRESET = 'picture_preset'
/** Its one choice, and the third value of the "Graphics preset" row. */
export const PS5_PRO = 'ps5-pro'

/**
 * What the "Graphics preset" row shows: the console profile, or PS5 Pro. PS5 Pro is the Series X with the game's picture
 * preset on (one line of settings.ini, which the game's F1 menu writes too): it fills only the settings left at default.
 * The game does not use it on a Series S, which then shows as it is.
 */
export function graphicsPreset(launch: Pick<LaunchOptions, 'console'>, values: Values): string {
  return launch.console === 'series-x' && settingValue(values, PICTURE_PRESET) === PS5_PRO ? PS5_PRO : launch.console
}

/** Under 12 GB of video memory, where PS5 Pro may be too heavy (a 12 GB card reports a little less; as in F1). */
export function ps5ProTooHeavy(hardware: Pick<Hardware, 'vramBytes'> | null | undefined): boolean {
  const mb = (hardware?.vramBytes ?? 0) / 2 ** 20
  return mb > 0 && mb < 11_500
}

type Card = Pick<Hardware, 'gpu' | 'vendor' | 'series'>

/** The key under which `ps5ProWrites` names the launch option `dlssPreset`; the others are settings.ini's. */
export const DLSS_PRESET = 'dlssPreset'

/**
 * What choosing PS5 Pro in the launcher sets besides the picture, as settings of the player's: the upscaler at Quality
 * (DLSS with the model the game picks for it, FSR on a card without DLSS), frame generation 2× (DLSS's on an RTX 40 or 50, FSR's on any
 * other card), Reflex Boost on NVIDIA, no frame-rate cap and reflections in full detail. On a Mac: MetalFX, by DLSS's name, and FSR's.
 */
export function ps5ProWrites(hardware: Card | null | undefined): Values {
  const dlss = hasDlss(hardware)
  const mac = isApple(hardware)
  return {
    upscaler: dlss ? 'dlss' : 'fsr',
    upscaler_mode: 'quality',
    frame_generation: '2x',
    frame_generator: !mac && isRtx40or50(hardware) ? 'dlss' : 'fsr',
    frame_rate: 'unlimited',
    full_reflections: 'on',
    ...(dlss && !mac ? { [DLSS_PRESET]: 'default', reflex: 'boost' } : {}),
  }
}
