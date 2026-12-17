import type { Config, Hardware, LaunchOptions, Values } from '../backend/types'
import { t, tId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { isNvidiaOrUnknown, settingValue } from '../settings/rules'
import type { SettingsStore } from './settings.svelte'
import { recommendedPreset } from './setup.svelte'

/** One part of the advice: a launch option (the console profile) or a game setting, with the value advised. */
export interface Advised {
  /** The Settings row id (the launch option's key or the game setting's key). */
  key: string
  kind: 'launch' | 'setting'
  value: string
}

/** The whole advice for this PC: the card, then what it advises in the order the line reads. */
export interface Recommended {
  gpu: string | null
  /** Video memory in whole GB, or null when the backend did not read it. */
  vramGb: number | null
  advised: Advised[]
}

/**
 * The launcher's advice for this PC, in one place: PC Setup's preset by video memory (`recommendedPreset`: the console
 * profile, and the textures only when it lowers them, as "Apply recommended" does) and the Upscaling advice (DLSS
 * Quality, DLSS frame generation 2× and Reflex on NVIDIA; FSR Quality and FSR frame generation 2× elsewhere). The MFG
 * Unlocker is never part of it: it serves RTX 20 and 30 cards only and keeps its own row. Null while the hardware is not
 * read yet. A card whose name is not known gets the FSR setup (as the legacy `isNvidiaGpu`).
 */
export function recommendedSetup(hardware: Hardware | null): Recommended | null {
  if (!hardware) return null
  const gpu = hardware.gpu ?? null
  const nvidia = gpu !== null && gpu !== '' && isNvidiaOrUnknown(hardware)
  const advised: Advised[] = []
  const preset = recommendedPreset(hardware)
  if (preset) {
    advised.push({ key: 'console', kind: 'launch', value: preset.console })
    if (preset.texture !== 'default') advised.push({ key: 'texture_detail', kind: 'setting', value: preset.texture })
  }
  const generator = nvidia ? 'dlss' : 'fsr'
  advised.push(
    { key: 'upscaler', kind: 'setting', value: generator },
    { key: 'upscaler_mode', kind: 'setting', value: 'quality' },
    { key: 'frame_generation', kind: 'setting', value: '2x' },
    { key: 'frame_generator', kind: 'setting', value: generator },
  )
  if (nvidia) advised.push({ key: 'reflex', kind: 'setting', value: 'on' })
  const gb = (hardware.vramBytes ?? 0) / 2 ** 30
  return { gpu: gpu || null, vramGb: gb > 0 ? Math.round(gb) : null, advised }
}

function currentOf(item: Advised, config: Config, values: Values): string {
  return item.kind === 'launch'
    ? String(config.launch[item.key as keyof LaunchOptions] ?? '')
    : settingValue(values, item.key)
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
 * Sets every part of the advice that differs, at once: the console profile as a launch option, the rest as game
 * settings; then waits for the writes (as PC Setup's "Apply recommended").
 */
export async function applyRecommended(
  settings: Pick<SettingsStore, 'config' | 'values' | 'setLaunch' | 'setValue' | 'flush'>,
  reco: Recommended | null,
): Promise<void> {
  if (!reco) return
  for (const item of reco.advised) {
    // Asked at each one: the console, the first, may have put back what PS5 Pro had replaced.
    if (currentOf(item, settings.config, settings.values) === item.value) continue
    if (item.kind === 'launch') settings.setLaunch(item.key as 'console', item.value)
    else settings.setValue(item.key, item.value)
  }
  await settings.flush()
}

const UPSCALERS: Record<string, string> = { dlss: 'DLSS', fsr: 'FSR' }

/** An advised value as the Settings rows show it ("Series S", "−2 levels", "Quality"). */
export function advisedLabel(key: string, value: string): string {
  if (key === 'console') {
    return value === 'series-x'
      ? t('settings.graphics.console.option.series_x')
      : t('settings.graphics.console.option.series_s')
  }
  return tId(choiceId(key, value), UPSCALERS[value] ?? value)
}

/** The advice in one line: "Series S · Textures −2 levels · DLSS Quality (K by default) · FG DLSS 2× · Reflex". */
export function recommendedLine(reco: Recommended): string {
  const of = (key: string): string | undefined => reco.advised.find((item) => item.key === key)?.value
  const parts: string[] = []
  const profile = of('console')
  if (profile) parts.push(advisedLabel('console', profile))
  const texture = of('texture_detail')
  if (texture) parts.push(t('settings.reco.textures', { value: advisedLabel('texture_detail', texture) }))
  const upscaler = of('upscaler')
  const mode = of('upscaler_mode')
  if (upscaler && mode) {
    const name = `${advisedLabel('upscaler', upscaler)} ${advisedLabel('upscaler_mode', mode)}`
    // The render preset is not part of the advice: the game's default, K, unless the player picked another.
    parts.push(upscaler === 'dlss' ? t('settings.reco.dlss', { value: name }) : name)
  }
  const generation = of('frame_generation')
  const generator = of('frame_generator')
  if (generation && generator) {
    parts.push(`FG ${advisedLabel('frame_generator', generator)} ${generation.replace(/x$/i, '×')}`)
  }
  if (of('reflex') === 'on') parts.push('Reflex')
  return parts.join(' · ')
}
