import type { LaunchOptions } from '../backend/types'
import type { Lang } from '../i18n/index.svelte'
import { onByItself, type LayoutRow } from '../settings/layout'
import { MENU_PREFIX, xefgWrites } from '../settings/rules'
import type { ThemeId } from './theme'
import type { Stores } from './stores'

/** What a control hands over: a switch a boolean, a slider a number, a number field a number or null, the rest a text. */
export type RowInput = string | number | boolean | null

/** A size in GB as the settings keep it: nothing for the game's own choice. (A row's reset hands on the null itself.) */
function sizeOf(input: unknown): number | null {
  return input === null || input === '' ? null : Number(input)
}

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
      if (source.key === 'engine') {
        stores.engine.choose(String(input))
        return
      }
      if (source.key === 'console') {
        stores.settings.setGraphicsPreset(String(input), stores.hardware.current)
        return
      }
      // Another choice than the one that is being made: its button begins that.
      if (source.key === 'texturesAhead' && stores.textures.now?.running) void stores.textures.pause().catch(() => {})
      // Its files come by themselves with the choice, if they are not there.
      if (source.key === 'cardTextures' && input !== 'no') void stores.cardTextures.fetch()
      if (source.key === 'gameDisplay') {
        // Its name is kept with it, to show while it is not connected.
        const display = stores.displays.current?.find(({ id }) => id.toLowerCase() === String(input).toLowerCase())
        stores.settings.setLaunch('gameDisplayName', display?.name ?? '')
      }
      const value =
        source.key === 'subrenderWorkers' ? Number(input) : source.key === 'dstorageCacheGb' ? sizeOf(input) : input
      stores.settings.setLaunch(source.key, value as LaunchOptions[typeof source.key])
      return
    }
    case 'setting': {
      // A switch writes the choice it stands for.
      const value = typeof input === 'boolean' ? (input ? 'on' : 'off') : String(input)
      // XeFG off an Intel card makes 2× only: a 3× or more already set comes down to 2× (`xefgWrites`).
      const more = xefgWrites(source.key, value, stores.settings.values, stores.hardware.current)
      stores.settings.setValue(source.key, value)
      for (const write of more) stores.settings.setValue(write.key, write.value)
      return
    }
    case 'f1':
      stores.settings.setValue(
        MENU_PREFIX + source.key,
        input === onByItself(source.key) ? 'default' : input === true ? '1' : '0',
      )
      return
    case 'app':
      if (source.key === 'language') stores.settings.setLanguage(String(input) as '' | Lang)
      else if (source.key === 'theme') stores.settings.setTheme(String(input) as ThemeId)
      else if (source.key === 'minimizeWhilePlaying') stores.playWindow.set(input === true || input === 'true')
      else if (source.key === 'countPlays') stores.settings.setCountPlays(input === true || input === 'true')
      else stores.uiScale.set(input === 'auto' ? 'auto' : Number(input) / 100)
      return
    case 'path':
    case 'action':
      return
  }
}
