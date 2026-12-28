import type { GameDisplay, LaunchOptions } from '../backend/types'
import { t } from '../i18n/index.svelte'

/** A display as Windows' own settings number it; the number tells two monitors of the same model apart. */
export function displayName({ number, name, width, height, builtin }: GameDisplay): string {
  const unnamed = t(builtin ? 'settings.graphics.gameDisplay.builtin' : 'settings.graphics.gameDisplay.unnamed')
  return t('settings.graphics.gameDisplay.display', { name: name || unnamed, number }) + ` (${width}×${height})`
}

/** The connected displays as choices; the one chosen stays among them while it is not connected. */
export function displayChoices(
  launch: Pick<LaunchOptions, 'gameDisplay' | 'gameDisplayName'>,
  displays: readonly GameDisplay[] | null,
): { value: string; label: string }[] {
  const { gameDisplay, gameDisplayName } = launch
  const isChosen = (id: string): boolean => id.toLowerCase() === gameDisplay.toLowerCase()
  const list = (displays ?? []).map((display) => ({
    value: isChosen(display.id) ? gameDisplay : display.id,
    label: displayName(display),
  }))
  const known = ['last', 'primary', ''].includes(gameDisplay) || list.some(({ value }) => value === gameDisplay)
  if (known) return list
  const name = gameDisplayName || t('settings.graphics.gameDisplay.unnamed')
  const gone = displays === null ? name : t('settings.graphics.gameDisplay.gone', { name })
  return [...list, { value: gameDisplay, label: gone }]
}
