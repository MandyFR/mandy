import type { MessageId } from '../i18n/index.svelte'
import { advancedValue } from './rules'

interface Hold {
  /** The choices the game still takes; the others are kept down to its limit (`leonida_hle::settings` `held`). */
  offers: readonly string[]
  /** Set to 1 in the advanced options, it lifts the hold. */
  variable: string
  why: MessageId
}

// The limit of three of them is the game's own value, which the launcher does not know: only Low is sure to be under it.
const LOW = ['low']
const HOLDS: Record<string, Hold> = {
  rt_directional_shadows: { offers: LOW, variable: 'LEONIDA_RT_SUN_ABOVE_LOW', why: 'settings.held.hair' },
  tree_quality: { offers: LOW, variable: 'LEONIDA_TREES_ABOVE_RETAIL', why: 'settings.held.trees' },
  imposter_quality: { offers: LOW, variable: 'LEONIDA_TREES_ABOVE_RETAIL', why: 'settings.held.trees' },
  alpha_transmission: { offers: LOW, variable: 'LEONIDA_THIN_LIGHT_ABOVE_RETAIL', why: 'settings.held.faces' },
  rt_local_shadows: { offers: LOW, variable: 'LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL', why: 'settings.held.lamps' },
  global_illumination_quality: {
    offers: ['low', 'medium', 'high'],
    variable: 'LEONIDA_RT_GI_ULTRA',
    why: 'settings.held.fog',
  },
}

/** What holds a game setting, above which the picture breaks; null for the others and where the player lifted it. */
export function holdOf(key: string, advanced: string): Hold | null {
  const hold = HOLDS[key]
  return hold && advancedValue(advanced, hold.variable) !== '1' ? hold : null
}

/** Whether a choice is offered under `hold` (the default always is). */
export function offeredUnder(hold: Hold | null, value: string): boolean {
  return hold === null || value === 'default' || hold.offers.includes(value)
}
