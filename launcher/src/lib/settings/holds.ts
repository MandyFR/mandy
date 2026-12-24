import { advancedValue } from './rules'

interface Hold {
  /** The choices the game still takes; the others are kept down to its limit (`leonida_hle::settings` `held`). */
  offers: readonly string[]
  /** What a saved value above them shows as: what the game then runs. */
  top: string
  /** Set to 1 in the advanced options, it lifts the hold. */
  variable: string
}

const HOLDS: Record<string, Hold> = {
  // The limit is the game's own value, which the launcher does not know: only Low is sure to be under it.
  rt_local_shadows: { offers: ['low'], top: 'default', variable: 'LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL' },
  global_illumination_quality: { offers: ['low', 'medium', 'high'], top: 'high', variable: 'LEONIDA_RT_GI_ULTRA' },
  // Above Medium, trees at some distance are gone.
  tree_quality: { offers: ['low', 'medium'], top: 'medium', variable: 'LEONIDA_TREES_ABOVE_MEDIUM' },
}

/**
 * What holds a game setting, above which the picture breaks; null for the others and where the player lifted it. The
 * choices above it are not shown, and nothing says so.
 */
export function holdOf(key: string, advanced: string): Hold | null {
  const hold = HOLDS[key]
  return hold && advancedValue(advanced, hold.variable) !== '1' ? hold : null
}

/** Whether a choice is offered under `hold` (the default always is). */
export function offeredUnder(hold: Hold | null, value: string): boolean {
  return hold === null || value === 'default' || hold.offers.includes(value)
}

/** A setting's saved value as it shows: one above what holds it comes down to what the game runs. */
export function shownUnder(hold: Hold | null, value: string): string {
  return hold === null || offeredUnder(hold, value) ? value : hold.top
}
