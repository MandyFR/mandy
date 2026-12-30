import type { Definition, Hardware, LaunchOptions, Values } from '../backend/types'
import { PICTURE_PRESET, PS5_PRO, graphicsPreset } from './profile'
import { cardName, hasDlss, isApple, settingValue } from './rules'

/** The four profiles of the SETTINGS page, from the lightest. "Custom" is any other state (`activeProfile` null). */
export const PROFILE_IDS = ['performance', 'balanced', 'quality', 'ultra'] as const
export type ProfileId = (typeof PROFILE_IDS)[number]

/** The key a profile's console goes by; the others are settings.ini's. */
export const CONSOLE = 'console'

/**
 * What a profile sets, and nothing else. Not the output size, frame generation, the crowd or the draw distance: a
 * profile must not take away anything the player does not see written on it.
 */
export const PROFILE_KEYS = [CONSOLE, PICTURE_PRESET, 'upscaler', 'upscaler_mode', 'texture_detail'] as const

/** Ray tracing, in the file of the game's F1 menu: on unless it says 0. */
export const RAY_TRACING = 'menu_style.ray_tracing'

/** What the advice for the PC sets beside a profile (`recommendedSetup`): "Custom" gives it back too. */
export const BESIDE_KEYS = ['frame_generation', 'frame_generator', 'reflex', RAY_TRACING, 'resolution'] as const

/** The console (PS5 Pro is the Series X with the picture preset) and the upscaler's modes, the first one offered. */
const RECIPES: Record<ProfileId, { preset: string; modes: readonly string[] }> = {
  performance: { preset: 'series-s', modes: ['quality'] },
  balanced: { preset: 'series-x', modes: ['quality'] },
  quality: { preset: PS5_PRO, modes: ['quality'] },
  // DLAA, or FSR's own: the upscaler as anti-aliasing alone, at the full size.
  ultra: { preset: PS5_PRO, modes: ['native', 'ultra quality', 'quality'] },
}

/** On a Mac the lighter two have MetalFX at Performance, as a first start there: measured on an M4 Max (docs/macos.md). */
const MODES_ON_A_MAC: Partial<Record<ProfileId, readonly string[]>> = {
  performance: ['performance'],
  balanced: ['performance'],
}

type Card = Pick<Hardware, 'gpu' | 'vendor' | 'series' | 'vramBytes'>

/**
 * The texture detail for a card's memory: the game's own table (`tier` and the texture lines of `propose`,
 * crates/leonida-hle/src/settings/recommend.rs; change both together). The Series S leaves a card of 8 GB room for the
 * whole textures. Null when the memory is not known.
 */
export function textureForMemory(vramBytes: number | null | undefined, preset?: string): string | null {
  const mb = (vramBytes ?? 0) / 2 ** 20
  if (mb <= 0) return null
  if (mb < 7000) return '2 levels down'
  if (mb < 9000 && preset !== 'series-s') return '1 level down'
  return 'default'
}

/** The upscaler of a card, as the game takes it by itself: DLSS where the card has it, else FSR. Null: card not known. */
function upscalerOf(hardware: Card | null | undefined): string | null {
  if (!cardName(hardware)) return null
  return hasDlss(hardware) ? 'dlss' : 'fsr'
}

/** What a profile is on this PC, as the values its settings take. */
export interface ProfileSettings {
  /** Of the row "Graphics preset": a console, or PS5 Pro. */
  preset: string
  /** Null: the card is not known, and the upscaler stays the one there is (the card's own when it is off). */
  upscaler: string | null
  mode: string
  /** Null: the card's memory is not known, and the texture detail stays as it is. */
  texture: string | null
}

export function profileSettings(
  id: ProfileId,
  hardware: Card | null | undefined,
  definitions: readonly Definition[] = [],
): ProfileSettings {
  const { preset, modes: usual } = RECIPES[id]
  const modes = (isApple(hardware) && MODES_ON_A_MAC[id]) || usual
  const offered = definitions.find((d) => d.key === 'upscaler_mode')?.choices ?? []
  return {
    preset,
    upscaler: upscalerOf(hardware),
    mode: modes.find((mode) => offered.includes(mode)) ?? modes[0] ?? 'quality',
    texture: textureForMemory(hardware?.vramBytes, preset),
  }
}

/** The writes that make a profile (`PROFILE_KEYS`), from the settings as they are. */
export function profileWrites(settings: ProfileSettings, values: Values): Values {
  const pro = settings.preset === PS5_PRO
  const writes: Values = {
    [CONSOLE]: pro ? 'series-x' : settings.preset,
    [PICTURE_PRESET]: pro ? PS5_PRO : 'default',
    upscaler_mode: settings.mode,
  }
  if (settings.upscaler) writes.upscaler = settings.upscaler
  else if (settingValue(values, 'upscaler') === 'off') writes.upscaler = 'default'
  if (settings.texture) writes.texture_detail = settings.texture
  return writes
}

/** Whether the settings are those of a profile: `default` counts as what the game does with it. */
function isProfile(settings: ProfileSettings, launch: Pick<LaunchOptions, 'console'>, values: Values): boolean {
  const upscaler = settingValue(values, 'upscaler')
  const texture = settingValue(values, 'texture_detail')
  return (
    graphicsPreset(launch, values) === settings.preset &&
    (settings.upscaler === null ? upscaler !== 'off' : upscaler === settings.upscaler || upscaler === 'default') &&
    settingValue(values, 'upscaler_mode') === settings.mode &&
    (settings.texture === null || (texture === 'full' ? 'default' : texture) === settings.texture)
  )
}

/** The profile the settings are now; null for the player's own ("Custom"). */
export function activeProfile(
  launch: Pick<LaunchOptions, 'console'>,
  values: Values,
  hardware: Card | null | undefined,
  definitions: readonly Definition[] = [],
): ProfileId | null {
  return PROFILE_IDS.find((id) => isProfile(profileSettings(id, hardware, definitions), launch, values)) ?? null
}
