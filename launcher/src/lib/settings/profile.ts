import type { Hardware, LaunchOptions, Values } from '../backend/types'
import { settingValue } from './rules'

/** settings.ini's key of the picture preset (settings.rs `PICTURE_PRESET`). */
export const PICTURE_PRESET = 'picture_preset'
/** Its one choice, and the third value of the "Graphics preset" row. */
export const PS5_PRO = 'ps5-pro'

/**
 * What the "Graphics preset" row shows: the console profile, or PS5 Pro. PS5 Pro is the Series X with the game's picture
 * preset on (one line of settings.ini, which the game's F1 menu writes too): it fills only the settings left at default,
 * so leaving it gives back everything as it was. The game does not use it on a Series S, which then shows as it is.
 */
export function graphicsPreset(launch: Pick<LaunchOptions, 'console'>, values: Values): string {
  return launch.console === 'series-x' && settingValue(values, PICTURE_PRESET) === PS5_PRO ? PS5_PRO : launch.console
}

/** Under 12 GB of video memory, where PS5 Pro may be too heavy (a 12 GB card reports a little less; as in F1). */
export function ps5ProTooHeavy(hardware: Pick<Hardware, 'vramBytes'> | null | undefined): boolean {
  const mb = (hardware?.vramBytes ?? 0) / 2 ** 20
  return mb > 0 && mb < 11_500
}
