// The rows of the quick settings drawer (INVENTORY 3.5): the layout's own rows for these keys, with the few choices the
// drawer offers for each. The full lists are SETTINGS's (T17); a value outside the short list shows as an extra choice.

import type { Config, Definition, LaunchOptions, Values } from '../../lib/backend/types'
import { t, tId, type MessageId } from '../../lib/i18n/index.svelte'
import { choiceId } from '../../lib/settings/choices'
import { SETTINGS_LAYOUT, isDimmed, type LayoutRow } from '../../lib/settings/layout'
import { PS5_PRO, graphicsPreset } from '../../lib/settings/profile'
import { settingValue } from '../../lib/settings/rules'
import { sizeName } from '../../lib/state/recommended'
import { onMac } from '../../lib/util'

export const QUICK_IDS = [
  'console',
  'resolution',
  'upscaler',
  'upscaler_mode',
  'frame_generation',
  'frame_generator',
  'frame_rate',
] as const

const ALL_ROWS: LayoutRow[] = [...SETTINGS_LAYOUT.image, ...SETTINGS_LAYOUT.display].flatMap((s) => s.rows)

/** The layout's rows for the QUICK ids in the drawer's order, with the settings' own names ("Mode") and lists. */
export const QUICK_ROWS: LayoutRow[] = QUICK_IDS.map((id) => {
  const row = ALL_ROWS.find((r) => r.id === id)
  if (!row) throw new Error(`quick settings: no layout row "${id}"`)
  const control = row.control === 'stepper' ? 'select' : row.control
  return row.source.kind === 'setting'
    ? { ...row, control, label: `setting.${row.source.key}.label` as MessageId }
    : row
})

/** The sizes the backend accepts (settings.rs), for when the definitions are not there. */
const RESOLUTIONS = [
  '5120x2160',
  '3840x2400',
  '3840x2160',
  '5120x1440',
  '3840x1600',
  '3440x1440',
  '3840x1080',
  '2560x1600',
  '2560x1440',
  '2560x1080',
  '1920x1200',
  '1920x1080',
  '1680x1050',
  '1664x936',
  '1280x800',
  '1280x720',
]

const SHORT_LISTS: Record<string, readonly string[]> = {
  console: ['series-s', 'series-x', PS5_PRO],
  upscaler: ['default', 'off', 'dlss', 'fsr'],
  upscaler_mode: ['default', 'native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'],
  frame_generation: ['off', '2x', '3x', '4x'],
  frame_generator: ['default', 'dlss', 'fsr'],
  frame_rate: ['default', '30', '40', '60', 'unlimited'],
}

/** The launch options that hold text. */
export type TextLaunchKey = {
  [K in keyof LaunchOptions]: LaunchOptions[K] extends string ? K : never
}[keyof LaunchOptions]

/** Whether a launch option holds text: the only kind a drawer control (which gives text) may write. */
export function isTextLaunchKey(key: keyof LaunchOptions, launch: LaunchOptions): key is TextLaunchKey {
  return typeof launch[key] === 'string'
}

/** The current value of a quick row as the control shows it (frame generation reads Off for its default). */
export function quickValue(row: LayoutRow, config: Config, values: Values): string {
  const { source } = row
  if (row.id === 'console') return graphicsPreset(config.launch, values)
  if (source.kind === 'launch') return String(config.launch[source.key] ?? '')
  const value = source.kind === 'setting' ? settingValue(values, source.key) : ''
  return row.id === 'frame_generation' && value === 'default' ? 'off' : value
}

/** The short list of a row; on a Mac what it has of it (the launcher is told of no other choice), and Mandy's own generator. */
function shortList({ id, source }: LayoutRow, definitions: readonly Definition[]): readonly string[] {
  const list = SHORT_LISTS[id] ?? []
  const there = onMac() && source.kind === 'setting' && definitions.find(({ key }) => key === source.key)?.choices
  if (!there) return list
  const wanted = id === 'frame_generator' ? ['default', 'fsr', 'mvfg', 'dlss'] : list
  return wanted.filter((value) => value === 'default' || there.includes(value))
}

/** The values a quick row offers: its short list, the current value if that is not in it. */
export function quickChoices(
  row: LayoutRow,
  current: string,
  resolutions: readonly string[],
  definitions: readonly Definition[] = [],
): string[] {
  const base =
    row.id === 'resolution'
      ? ['default', ...(resolutions.length > 0 ? resolutions : RESOLUTIONS)]
      : [...shortList(row, definitions)]
  return current !== '' && !base.includes(current) ? [...base, current] : base
}

const NAMES: Record<string, string> = {
  dlss: 'DLSS',
  fsr: 'FSR',
  dittosr: 'DittoSR',
  mvfg: 'MVFG',
  ditto: 'DittoSR',
  xess: 'XeSS',
  xefg: 'XeFG',
}

const CONSOLES: Record<string, string> = { 'series-s': 'Series S', 'series-x': 'Series X', [PS5_PRO]: 'PS5 Pro' }

/** A value's label in the language: the setting's choice id when the table has it, else the value written plainly. */
export function quickLabel(row: LayoutRow, value: string): string {
  if (row.id === 'console') return CONSOLES[value] ?? value
  if (row.id === 'resolution') {
    if (value === 'default') return t('drawer.resolution.auto')
    return sizeName(value)
  }
  if (value === 'default') return t('play.summary.auto')
  const key = row.source.key
  const plain =
    NAMES[value] ?? (/^\d+x$/i.test(value) ? value.replace(/x$/i, '×') : value.charAt(0).toUpperCase() + value.slice(1))
  return tId(choiceId(String(key), value), plain)
}

/** Whether a quick row is dimmed by the value of the others (the layout's rule). */
export function quickDimmed(row: LayoutRow, config: Config, values: Values): boolean {
  return isDimmed(row, (id) => {
    const other = QUICK_ROWS.find((r) => r.id === id)
    return other ? quickValue(other, config, values) : ''
  })
}
