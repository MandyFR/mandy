import type { LaunchOptions } from '../backend/types'
import type { Lang } from '../i18n/index.svelte'
import type { LayoutRow } from '../settings/layout'
import type { ThemeId } from './theme'
import type { Stores } from './stores'

/** What a control hands over: a switch a boolean, a slider a number, a number field a number or null, the rest a text. */
export type RowInput = string | number | boolean | null

/**
 * A change of a row goes to the store its source names: a launch option to `setLaunch`, a game setting to `setValue`,
 * the window's own rows to the language, the theme and the interface size. Paths and buttons hold no value: their own
 * components act (`PathRow`, the two buttons of "Driver and cache").
 */
export function commitRow(stores: Stores, row: LayoutRow, input: RowInput): void {
  const { source } = row
  switch (source.kind) {
    case 'launch': {
      if (source.key === 'useMfgUnlocker') {
        stores.settings.setMfgUnlocker(Boolean(input), stores.hardware.current)
        return
      }
      const value = source.key === 'subrenderWorkers' ? Number(input) : input
      stores.settings.setLaunch(source.key, value as LaunchOptions[typeof source.key])
      return
    }
    case 'setting':
      stores.settings.setValue(source.key, String(input))
      return
    case 'app':
      if (source.key === 'language') stores.settings.setLanguage(String(input) as '' | Lang)
      else if (source.key === 'theme') stores.settings.setTheme(String(input) as ThemeId)
      else stores.uiScale.set(input === 'auto' ? 'auto' : Number(input) / 100)
      return
    case 'path':
    case 'action':
      return
  }
}
