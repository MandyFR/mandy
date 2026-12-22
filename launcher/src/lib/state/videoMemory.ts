import type { Config, Definition, Hardware, Values, VideoMemory } from '../backend/types'
import { CONSOLE } from '../settings/profiles'
import { PICTURE_PRESET, PS5_PRO, graphicsPreset } from '../settings/profile'
import { settingValue } from '../settings/rules'
import { shownChoice } from './settingsView'

/** What the "Video memory" card says of the last game (video_memory.rs measures it). */
export type MemoryView =
  /** No game measured yet, or its figures are of another card or of other settings: no number is shown. */
  | { kind: 'none' | 'other-card' | 'other-settings' }
  /** `brief`: over the budget for a moment only. */
  | { kind: 'measured'; usedMb: number; budgetMb: number; state: 'ok' | 'brief' | 'over' }

/** The game says its figures every five seconds or so: over its budget this many times is no longer a moment. */
const OVER = 3

/** The settings a measure was made with, by their key in it (`KEYS` and `Watch::new`, video_memory.rs). */
const LAUNCH_KEYS = ['streamBudget', 'cardBudget'] as const
const SETTING_KEYS = [PICTURE_PRESET, 'upscaler', 'upscaler_mode', 'texture_detail', 'neural_rendering', 'dlss_rr']

type Card = Pick<Hardware, 'gpu'>

function sameSettings(then: Values, config: Config, values: Values, definitions: readonly Definition[]): boolean {
  const { launch } = config
  const shown = (key: string, value: string): string =>
    shownChoice(
      value,
      definitions.find((d) => d.key === key),
    )
  const same = (key: string): boolean => shown(key, then[key] ?? 'default') === shown(key, settingValue(values, key))
  // What generates the frames matters only while something does.
  const generates = (value: string): boolean => value !== 'default' && value !== 'off'
  const generation = settingValue(values, 'frame_generation')
  return (
    then.console === launch.console &&
    (then.resolution ?? 'default') === launch.resolution &&
    LAUNCH_KEYS.every((key) => (then[key] ?? '') === String(launch[key] ?? '')) &&
    SETTING_KEYS.every(same) &&
    generates(then.frame_generation ?? 'default') === generates(generation) &&
    (!generates(generation) || (same('frame_generation') && same('frame_generator')))
  )
}

export function memoryView(
  measured: VideoMemory | null | undefined,
  hardware: Card | null,
  config: Config,
  values: Values,
  definitions: readonly Definition[],
): MemoryView {
  if (!measured || measured.budgetMb <= 0) return { kind: 'none' }
  if (measured.gpu !== (hardware?.gpu ?? '')) return { kind: 'other-card' }
  if (!sameSettings(measured.settings, config, values, definitions)) return { kind: 'other-settings' }
  const { usedMb, budgetMb, over } = measured
  return { kind: 'measured', usedMb, budgetMb, state: over >= OVER ? 'over' : over > 0 ? 'brief' : 'ok' }
}

/** One thing to lower: which, and the settings it writes. */
export interface MemoryFix {
  what: 'texture' | 'frame-generation' | 'mode' | 'console'
  /** The value it goes to, for its text (of the row "Graphics preset" for the console). */
  value: string
  writes: Values
}

/** The upscaler's modes from the sharpest; under Performance the picture suffers more than the memory gains. */
const MODES = ['native', 'ultra quality', 'quality', 'balanced', 'performance']

/**
 * The one setting to lower after a game that asked for more memory than there was, the least seen first: the textures by
 * a level, frame generation, the upscaler's mode by a step, the console by a step, then the textures again. Null when
 * all of them are down already.
 */
export function memoryFix(config: Config, values: Values, definitions: readonly Definition[]): MemoryFix | null {
  const shown = (key: string): string =>
    shownChoice(
      settingValue(values, key),
      definitions.find((d) => d.key === key),
    )
  const texture = shown('texture_detail')
  const lowerTexture = (value: string): MemoryFix => ({
    what: 'texture',
    value,
    writes: { texture_detail: value },
  })
  if (texture === 'full' || texture === 'default') return lowerTexture('1 level down')

  if (!['default', 'off'].includes(settingValue(values, 'frame_generation'))) {
    return { what: 'frame-generation', value: 'off', writes: { frame_generation: 'off' } }
  }

  const mode = MODES[MODES.indexOf(shown('upscaler_mode')) + 1]
  if (mode && MODES.includes(shown('upscaler_mode')) && settingValue(values, 'upscaler') !== 'off') {
    return { what: 'mode', value: mode, writes: { upscaler_mode: mode } }
  }

  const preset = graphicsPreset(config.launch, values)
  if (preset !== 'series-s') {
    const lower = preset === PS5_PRO ? 'series-x' : 'series-s'
    return { what: 'console', value: lower, writes: { [CONSOLE]: lower, [PICTURE_PRESET]: 'default' } }
  }

  return texture === '1 level down' ? lowerTexture('2 levels down') : null
}
