import type { Config, Hardware, LaunchOptions, Values } from '../backend/types'
import { t, tId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { graphicsPreset } from '../settings/profile'
import { BESIDE_KEYS, profileSettings, type ProfileId } from '../settings/profiles'
import { cardName, isApple, isNvidiaOrUnknown, isRtx40or50, settingValue } from '../settings/rules'
import type { SettingsStore } from './settings.svelte'
import { recommendedPreset } from './setup.svelte'

/** One part of the advice: a launch option (the console profile) or a game setting, with the value advised. */
export interface Advised {
  /** The Settings row id (the launch option's key or the game setting's key). */
  key: string
  kind: 'launch' | 'setting'
  value: string
}

/** The whole advice for this PC. */
export interface Recommended {
  profile: ProfileId
  advised: Advised[]
  /** An output size to come down to, only while the one of `over` is chosen: said on its row, never applied with the rest. */
  resolution: { over: string; value: string } | null
}

/**
 * The profile advised for a card, by its memory (`recommendedPreset`, PC Setup's and `leonida recommend`'s bound: Series S
 * under 11 GB, Series X from it). Null for a card whose name or memory is not known: nothing is advised then. A Mac's
 * chip has no memory of its own: the Series X is for the largest, one of which it was measured on (docs/macos.md).
 */
export function recommendedProfile(hardware: Hardware | null): ProfileId | null {
  if (!cardName(hardware)) return null
  if (isApple(hardware)) return /\b(Max|Ultra)\b/.test(hardware?.gpu ?? '') ? 'balanced' : 'performance'
  const preset = recommendedPreset(hardware)
  if (!preset) return null
  return preset.console === 'series-x' ? 'balanced' : 'performance'
}

/** The line `frame_generation` of the game's table (crates/leonida-hle/src/settings/recommend.rs `propose`): from 10 GB. */
function advisesFrameGeneration(hardware: Hardware): boolean {
  if (isApple(hardware)) return true
  const mb = (hardware.vramBytes ?? 0) / 2 ** 20
  return mb >= 9000 && (isRtx40or50(hardware) || /\bRX\s*[679]\d{3}\b/i.test(hardware.gpu ?? ''))
}

/** What the game generates with by itself on that card. */
function generatorOf(hardware: Hardware): string {
  if (isApple(hardware)) return 'mvfg'
  return isNvidiaOrUnknown(hardware) ? 'dlss' : 'fsr'
}

/**
 * The launcher's advice for this PC, in one place, from the game's own table (docs/recommended-settings.md): the profile
 * by video memory, with what it sets, frame generation 2× where the card carries it, Reflex on NVIDIA. The MFG Unlocker
 * is never part of it: it serves RTX 20 and 30 cards only and keeps its own row. Null while the card is not known.
 */
export function recommendedSetup(hardware: Hardware | null): Recommended | null {
  const profile = recommendedProfile(hardware)
  if (!hardware || !profile) return null
  const { preset, upscaler, mode, texture } = profileSettings(profile, hardware)
  const advised: Advised[] = [{ key: 'console', kind: 'launch', value: preset }]
  if (texture && texture !== 'default') advised.push({ key: 'texture_detail', kind: 'setting', value: texture })
  if (upscaler) advised.push({ key: 'upscaler', kind: 'setting', value: upscaler })
  advised.push({ key: 'upscaler_mode', kind: 'setting', value: mode })
  if (advisesFrameGeneration(hardware)) {
    advised.push(
      { key: 'frame_generation', kind: 'setting', value: '2x' },
      { key: 'frame_generator', kind: 'setting', value: generatorOf(hardware) },
    )
  }
  if (isNvidiaOrUnknown(hardware)) advised.push({ key: 'reflex', kind: 'setting', value: 'on' })
  const small = (hardware.vramBytes ?? 0) / 2 ** 20 < 9000
  if (isApple(hardware)) {
    // Of those that fill a Mac's own screen; whether the game opens on it only the list knows (`sizeChoices`). Measured on
    // an M4 Max: faster than 2560x1440 (docs/macos.md). The smaller chips were not: the next size down is a guess.
    const value = profile === 'balanced' ? '2304x1440' : '1728x1080'
    return { profile, advised, resolution: { over: '2560x1440', value } }
  }
  return { profile, advised, resolution: small ? { over: '3840x2160', value: '1920x1080' } : null }
}

/** The settings the game sets as advised by itself while they are at their default. */
const SAME_BY_DEFAULT: ReadonlySet<string> = new Set(['upscaler', 'frame_generator', 'reflex'])

function currentOf(item: Advised, config: Config, values: Values): string {
  // PS5 Pro is the Series X with the picture preset: not the Series X that is advised.
  if (item.key === 'console') return graphicsPreset(config.launch, values)
  if (item.kind === 'launch') return String(config.launch[item.key as keyof LaunchOptions] ?? '')
  const value = settingValue(values, item.key)
  return value === 'default' && SAME_BY_DEFAULT.has(item.key) ? item.value : value
}

/** The advised value of every row that differs from it, by row id (empty: everything is as advised). */
export function recommendedMisses(
  reco: Recommended | null,
  config: Config,
  values: Values,
): Readonly<Record<string, string>> {
  const misses: Record<string, string> = {}
  for (const item of reco?.advised ?? []) {
    if (currentOf(item, config, values) !== item.value) misses[item.key] = item.value
  }
  return misses
}

/** Everything is as advised (false while there is no advice). */
export function isRecommendedApplied(reco: Recommended | null, config: Config, values: Values): boolean {
  return reco !== null && Object.keys(recommendedMisses(reco, config, values)).length === 0
}

/**
 * Sets every part of the advice that differs, at once, then waits for the writes: the profile as SETTINGS does it (the
 * player's own settings are kept aside, and "Custom" puts them back) with what goes beside it, kept aside as well.
 */
export async function applyRecommended(
  settings: Pick<SettingsStore, 'config' | 'values' | 'applyProfile' | 'setLaunch' | 'setValue' | 'flush'>,
  reco: Recommended | null,
  hardware: Hardware | null,
): Promise<void> {
  if (!reco) return
  const beside = reco.advised.filter(
    (item) =>
      BESIDE_KEYS.some((key) => key === item.key) && currentOf(item, settings.config, settings.values) !== item.value,
  )
  settings.applyProfile(reco.profile, hardware, Object.fromEntries(beside.map(({ key, value }) => [key, value])))
  for (const item of reco.advised) {
    if (currentOf(item, settings.config, settings.values) === item.value) continue
    if (item.kind === 'launch') settings.setLaunch(item.key as 'console', item.value)
    else settings.setValue(item.key, item.value)
  }
  await settings.flush()
}

const UPSCALERS: Record<string, string> = { dlss: 'DLSS', fsr: 'FSR' }

/** What is advised for one row, when it is something else than what is set; null otherwise. */
export function rowAdvice(id: string, reco: Recommended | null, config: Config, values: Values): string | null {
  if (id === 'resolution') {
    return reco?.resolution?.over === config.launch.resolution ? reco.resolution.value : null
  }
  return recommendedMisses(reco, config, values)[id] ?? null
}

/** An output size as the rows show it: "2560 × 1440". */
export function sizeName(size: string): string {
  return size.replace(/^(\d+)\s*x\s*(\d+)$/i, '$1 × $2')
}

/** An advised value as the Settings rows show it ("Series S", "−2 levels", "Quality"). */
export function advisedLabel(key: string, value: string): string {
  if (key === 'resolution') return sizeName(value)
  if (key === 'console') {
    return value === 'series-x'
      ? t('settings.graphics.console.option.series_x')
      : t('settings.graphics.console.option.series_s')
  }
  return tId(choiceId(key, value), UPSCALERS[value] ?? value)
}
