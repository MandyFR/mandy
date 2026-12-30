import type { Config, Hardware, LaunchOptions, Values } from '../backend/types'
import { t, tId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { graphicsPreset } from '../settings/profile'
import { BESIDE_KEYS, RAY_TRACING, profileSettings, type ProfileId } from '../settings/profiles'
import {
  cardName,
  isApple,
  isNvidiaOrUnknown,
  isRtx40or50,
  isSmallMac,
  macTracesRays,
  settingValue,
} from '../settings/rules'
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
  return !isApple(hardware) && isNvidiaOrUnknown(hardware) ? 'dlss' : 'fsr'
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
    // With 16 or 18 GB the whole game does not fit: with the rays it took 1.4 GB more on an M3, and stood still while the
    // city loaded. (The game itself starts no such Mac with a larger picture; one that was chosen it leaves.)
    if (isSmallMac(hardware)) {
      if (macTracesRays(hardware)) advised.push({ key: RAY_TRACING, kind: 'setting', value: '0' })
      advised.push({ key: RESOLUTION, kind: 'launch', value })
    }
    return { profile, advised, resolution: { over: '2560x1440', value } }
  }
  return { profile, advised, resolution: small ? { over: '3840x2160', value: '1920x1080' } : null }
}

const RESOLUTION = 'resolution'
/** As many pixels a picture may have on a small Mac: those of 1920x1080. */
const SMALL_PICTURE = 1920 * 1080

const sidesOf = (size: string): [number, number] | null => {
  const sides = /^(\d+)x(\d+)$/.exec(size)
  return sides && [Number(sides[1]), Number(sides[2])]
}

function isSmallPicture(size: string): boolean {
  const sides = sidesOf(size)
  return !sides || sides[0] * sides[1] <= SMALL_PICTURE
}

/** The value a part of the advice has beside what is set: a smaller size keeps the shape of the one that was chosen. */
function valueOf(item: Advised, config: Config): string {
  const sides = item.key === RESOLUTION ? sidesOf(config.launch.resolution) : null
  return sides && sides[0] * 10 !== sides[1] * 16 ? '1920x1080' : item.value
}

/** The settings the game sets as advised by itself while they are at their default. */
const SAME_BY_DEFAULT: ReadonlySet<string> = new Set(['upscaler', 'frame_generator', 'reflex'])

function currentOf(item: Advised, config: Config, values: Values): string {
  // PS5 Pro is the Series X with the picture preset: not the Series X that is advised.
  if (item.key === 'console') return graphicsPreset(config.launch, values)
  // (Smaller than advised is as good, and `default` is the game's own choice, which goes by the Mac's memory.)
  if (item.key === RESOLUTION && isSmallPicture(config.launch.resolution)) return valueOf(item, config)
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
    const value = valueOf(item, config)
    if (currentOf(item, config, values) !== value) misses[item.key] = value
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
  const misses = recommendedMisses(reco, settings.config, settings.values)
  const beside = BESIDE_KEYS.flatMap((key) => (key in misses ? [[key, misses[key]!] as const] : []))
  settings.applyProfile(reco.profile, hardware, Object.fromEntries(beside))
  for (const { key, kind } of reco.advised) {
    const value = recommendedMisses(reco, settings.config, settings.values)[key]
    if (value === undefined) continue
    if (kind === 'launch') settings.setLaunch(key as 'console' | 'resolution', value)
    else settings.setValue(key, value)
  }
  await settings.flush()
}

/** What of the advice keeps a small Mac from running out of memory, where it is not as advised: said before a start. */
export function smallMacMisses(hardware: Hardware | null, config: Config, values: Values): Advised[] {
  if (!isSmallMac(hardware)) return []
  const reco = recommendedSetup(hardware)
  const misses = recommendedMisses(reco, config, values)
  const about = (reco?.advised ?? []).filter(({ key }) => key === RAY_TRACING || key === RESOLUTION)
  return about.flatMap((item) => (item.key in misses ? [{ ...item, value: misses[item.key]! }] : []))
}

const UPSCALERS: Record<string, string> = { dlss: 'DLSS', fsr: 'FSR' }

/** What is advised for one row, when it is something else than what is set; null otherwise. */
export function rowAdvice(id: string, reco: Recommended | null, config: Config, values: Values): string | null {
  const misses = recommendedMisses(reco, config, values)
  if (id === RESOLUTION && reco?.resolution?.over === config.launch.resolution) return reco.resolution.value
  return misses[id === 'rayTracing' ? RAY_TRACING : id] ?? null
}

/** An output size as the rows show it: "2560 × 1440". */
export function sizeName(size: string): string {
  return size.replace(/^(\d+)\s*x\s*(\d+)$/i, '$1 × $2')
}

/** An advised value as the Settings rows show it ("Series S", "−2 levels", "Quality"). */
export function advisedLabel(key: string, value: string): string {
  if (key === RESOLUTION) return sizeName(value)
  if (key === 'rayTracing' || key === RAY_TRACING) return value === '0' ? t('mods.state.off') : value
  if (key === 'console') {
    return value === 'series-x'
      ? t('settings.graphics.console.option.series_x')
      : t('settings.graphics.console.option.series_s')
  }
  return tId(choiceId(key, value), UPSCALERS[value] ?? value)
}
