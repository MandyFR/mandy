/** The four themes of the Sunrise launcher. */
export type ThemeId = 'sunset' | 'ember' | 'ocean' | 'mono'

export const THEME_IDS: readonly ThemeId[] = ['sunset', 'ember', 'ocean', 'mono']

/**
 * The preset each theme is stored as in `config.theme.preset`. They are presets the beta launcher accepts
 * (src-tauri/src/config.rs), so a tester can switch back to it. Sunrise never edits `theme.colors`.
 */
export const THEME_PRESET: Record<ThemeId, 'mandy' | 'ember' | 'obsidian' | 'zinc'> = {
  sunset: 'mandy',
  ember: 'ember',
  ocean: 'obsidian',
  mono: 'zinc',
}

/** The theme a stored preset shows as; the presets Sunrise dropped (paper, chalk) and unknown ones map to the nearest. */
export function themeFromPreset(preset: string): ThemeId {
  switch (preset) {
    case 'ember':
      return 'ember'
    case 'obsidian':
      return 'ocean'
    case 'zinc':
    case 'chalk':
      return 'mono'
    default:
      return 'sunset'
  }
}
