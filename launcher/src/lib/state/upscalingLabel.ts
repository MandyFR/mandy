import type { Hardware, Values } from '../backend/types'
import { t, tId, type MessageId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { PS5_PRO } from '../settings/profile'
import type { ProfileId } from '../settings/profiles'
import { cardName, hasDlss, settingValue } from '../settings/rules'

/** The profiles' names (written out in full so that `pnpm i18n` sees every id). */
export const PROFILE_LABEL: Readonly<Record<ProfileId, MessageId>> = {
  performance: 'settings.profile.performance',
  balanced: 'settings.profile.balanced',
  quality: 'settings.profile.quality',
  ultra: 'settings.profile.ultra',
}

const NAMES: Readonly<Record<string, string>> = { dlss: 'DLSS', fsr: 'FSR', dittosr: 'DittoSR', xess: 'XeSS' }

type Card = Pick<Hardware, 'gpu' | 'vendor' | 'series'>

/**
 * The upscaler's name: the one chosen, else the one the game takes on this card; null when that is not known. On a Mac
 * DLSS is MetalFX, as the choice itself is called there.
 */
export function upscalerName(upscaler: string, hardware: Card | null): string | null {
  const own = upscaler !== 'default' ? upscaler : cardName(hardware) ? cardUpscaler(hardware) : ''
  const name = NAMES[own]
  return name === undefined ? null : tId(choiceId('upscaler', own), name)
}

/** The name of the upscaler PS5 Pro sets on this card: FSR where the card is not known. */
export function ps5ProUpscaler(hardware: Card | null): string {
  return upscalerName(cardUpscaler(hardware), hardware) ?? 'FSR'
}

const cardUpscaler = (hardware: Card | null): string => (hasDlss(hardware) ? 'dlss' : 'fsr')

/** An upscaler's mode in words: "DLSS Quality", "DLAA" (DLSS at the full size), or the mode alone. */
export function modeLabel(name: string | null, mode: string): string {
  if (name === 'DLSS' && mode === 'native') return 'DLAA'
  const how = tId(choiceId('upscaler_mode', mode), mode)
  return name ? `${name} ${how}` : how
}

/** The mode as the settings have it now. */
export function currentName(values: Values, hardware: Card | null): string | null {
  return upscalerName(settingValue(values, 'upscaler'), hardware)
}

/** A value of the row "Graphics preset" in words. */
export function presetLabel(preset: string): string {
  if (preset === PS5_PRO) return t('settings.graphics.console.option.ps5_pro')
  return preset === 'series-x'
    ? t('settings.graphics.console.option.series_x')
    : t('settings.graphics.console.option.series_s')
}

/** A card's name as players say it: "RTX 4070 Laptop", "RX 7900 XTX", "Arc B580". */
export function shortCard(gpu: string): string {
  return (
    gpu
      .replace(/\((?:tm|r|c)\)/gi, ' ')
      .replace(/\b(?:nvidia|geforce|amd|radeon|intel|graphics|gpu)\b/gi, ' ')
      .replace(/\s+/g, ' ')
      .trim() || gpu.trim()
  )
}
