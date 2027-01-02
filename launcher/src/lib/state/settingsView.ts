import type { Config, Definition, Hardware, LaunchOptions, Values } from '../backend/types'
import { t, tId, type MessageId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { holdOf, shownUnder } from '../settings/holds'
import {
  SETTINGS_LAYOUT,
  isDimmed,
  onByItself,
  unplacedDefinitions,
  type LayoutRow,
  type LayoutSection,
  type SettingsTabId,
} from '../settings/layout'
import { PS5_PRO, graphicsPreset } from '../settings/profile'
import { MENU_PREFIX, advancedValue, f1Choice, isRx6000 } from '../settings/rules'
import { onMac } from '../util'
import { minimizesByDefault } from './playWindow.svelte'
import type { ThemeId } from './theme'

export type RowValue = string | number | boolean

/** What a row reads: the settings store's data and the window's own settings. */
export interface RowContext {
  config: Config
  /** settings.ini as it shows (an absent key is `default`), with the F1 menu file's own options (`MENU_PREFIX`). */
  values: Values
  definitions: readonly Definition[]
  /** The launch options the launcher starts with: a row differs from them when it is "changed". */
  defaultLaunch: LaunchOptions
  app: {
    language: string
    theme: ThemeId
    uiSize: number | 'auto'
    minimizeWhilePlaying?: boolean
    countPlays?: boolean
  }
}

export interface RowState {
  value: RowValue
  isDefault: boolean
  dimmed: boolean
}

const TAB_OF = new WeakMap<LayoutRow, SettingsTabId>()
const TABS = Object.keys(SETTINGS_LAYOUT) as SettingsTabId[]
for (const tab of TABS) for (const section of SETTINGS_LAYOUT[tab]) for (const row of section.rows) TAB_OF.set(row, tab)

function tabOf(row: LayoutRow): SettingsTabId | undefined {
  const known = TAB_OF.get(row)
  if (known) return known
  return TABS.find((tab) => SETTINGS_LAYOUT[tab].some((section) => section.rows.some((r) => r.id === row.id)))
}

/** The window's interface size as the option value of its row: `auto`, or the percent (`115`). */
export function uiSizeOption(size: number | 'auto'): string {
  return size === 'auto' ? 'auto' : String(Math.round(size * 100))
}

/** A game setting's value as the page shows it: the file's, brought down to what holds it (`holdOf`). */
function shownSetting(key: string, ctx: RowContext): string {
  return shownUnder(holdOf(key, ctx.config.launch.advanced), ctx.values[key] ?? 'default')
}

/**
 * The choice a setting has while it is not in the file, when the layer says which (`defaultDetail`: "off", "full",
 * "performance"); null when it is the title's own, which is not known here ("Auto").
 */
export function knownDefault(definition: Definition | undefined): string | null {
  const detail = definition?.defaultDetail ?? null
  return detail !== null && definition?.choices.includes(detail) ? detail : null
}

/** A setting's value as its control shows it: the known default instead of `default` (`knownDefault`). */
export function shownChoice(value: string, definition: Definition | undefined): string {
  return value === 'default' ? (knownDefault(definition) ?? value) : value
}

/** The value of a row and whether it is the default (paths, buttons and unreadable sources are never "changed"). */
function valueAndDefault(row: LayoutRow, ctx: RowContext): { value: RowValue; isDefault: boolean } {
  const { source } = row
  switch (source.kind) {
    case 'setting': {
      const value = shownSetting(source.key, ctx)
      const known = knownDefault(ctx.definitions.find((d) => d.key === source.key))
      return { value, isDefault: value === 'default' || value === known }
    }
    case 'launch': {
      if (source.key === 'console') {
        const value = graphicsPreset(ctx.config.launch, ctx.values)
        return { value, isDefault: value === ctx.defaultLaunch.console }
      }
      const current = ctx.config.launch[source.key]
      const value = current === null ? '' : current
      if (source.key === 'advanced') return { value, isDefault: String(current).trim() === '' }
      return { value, isDefault: current === ctx.defaultLaunch[source.key] }
    }
    case 'f1': {
      const byItself = onByItself(source.key)
      const on = (ctx.values[MENU_PREFIX + source.key] ?? (byItself ? '1' : '0')) === '1'
      return { value: on, isDefault: on === byItself }
    }
    case 'app': {
      if (source.key === 'language') return { value: ctx.app.language, isDefault: ctx.app.language === '' }
      if (source.key === 'theme') return { value: ctx.app.theme, isDefault: ctx.app.theme === 'sunset' }
      if (source.key === 'minimizeWhilePlaying') {
        const on = ctx.app.minimizeWhilePlaying ?? minimizesByDefault()
        return { value: on, isDefault: on === minimizesByDefault() }
      }
      if (source.key === 'countPlays') {
        const on = ctx.app.countPlays !== false
        return { value: on, isDefault: on }
      }
      return { value: uiSizeOption(ctx.app.uiSize), isDefault: ctx.app.uiSize === 'auto' }
    }
    case 'path':
      return { value: ctx.config.paths[source.key], isDefault: true }
    case 'action':
      return { value: '', isDefault: true }
  }
}

/**
 * The game's F1 menu choice a launch row shows while the launcher leaves it at its default (`f1Choice`): the display
 * mode, the two budgets, the MFG Unlocker. Null for any other row.
 */
export function rowF1Choice(row: LayoutRow, ctx: RowContext): string | null {
  return row.source.kind === 'launch'
    ? f1Choice(row.source.key, ctx.config.launch, ctx.defaultLaunch, ctx.values)
    : null
}

/** Rows of the launcher's own that are for Windows, for NVIDIA's cards, or for what the native engine does not hear of. */
const NOT_ON_A_MAC: ReadonlySet<string> = new Set([
  'shortcuts',
  'nvProfile',
  'useMfgUnlocker',
  'mfgDll',
  'dlssPreset',
  'gameDisplay',
  'givenZip',
])

/** Of the game's settings the launcher is told only those a Mac has (`ON_A_MAC` in crates/leonida-game/src/settings.rs). */
function hasPlaceOnAMac(row: LayoutRow, definitions: readonly Definition[]): boolean {
  const { id, source } = row
  return !NOT_ON_A_MAC.has(id) && (source.kind !== 'setting' || definitions.some(({ key }) => key === source.key))
}

/**
 * Whether a row has a place as the others stand, as in F1: the sync interval does nothing under a frame-rate cap, and
 * every choice of the cap is one. Only a cap of 0 in the advanced options takes it away.
 */
export function hasPlace(row: LayoutRow, ctx: RowContext): boolean {
  if (onMac() && !hasPlaceOnAMac(row, ctx.definitions)) return false
  return (
    row.id !== 'sync_interval' || Number(advancedValue(ctx.config.launch.advanced, 'LEONIDA_FRAME_RATE') || 1) === 0
  )
}

/** What the native engine makes of a row: nothing of the setting, nothing of this choice; null when it takes it. */
export function nativeLack(row: LayoutRow, value: RowValue, definition: Definition | undefined): MessageId | null {
  const { source } = row
  if (source.kind === 'launch') {
    // (The others count there as they are: `apps/leonida/src/native.rs` hands them on.)
    return source.key === 'console' && value === PS5_PRO ? 'native.row.ps5_pro' : null
  }
  if (source.kind !== 'setting' || definition?.native === undefined) return null
  if (definition.native === null) return 'native.row.none'
  const text = typeof value === 'boolean' ? (value ? 'on' : 'off') : String(value)
  return text === 'default' || definition.native.includes(text) ? null : 'native.row.choice'
}

/** The choices of the sun's ray-traced shadows above Low, and the variable that lets them through on a card that keeps them there. */
const SUN_ABOVE_LOW: readonly unknown[] = ['medium', 'high', 'ultra']
const SUN_STAYS_LOW = 'LEONIDA_NATIVE_SUN_STAYS_LOW'

/**
 * Why the native engine does not go by the choice made on this card: a Radeon RX 6000 is lost in the sun's ray-traced
 * shadows above Low, so they stay there (`keeps_the_sun_low`, native/crates/leonida-native-menu/src/does.rs). Null: it does.
 */
export function nativeHold(
  row: LayoutRow,
  value: RowValue,
  hardware: Hardware | null | undefined,
  advanced: string,
): MessageId | null {
  const { source } = row
  if (source.kind !== 'setting' || source.key !== 'rt_directional_shadows') return null
  if (!SUN_ABOVE_LOW.includes(value) || !isRx6000(hardware)) return null
  return ['0', 'off', 'false', 'no'].includes(advancedValue(advanced, SUN_STAYS_LOW).toLowerCase())
    ? null
    : 'native.row.sun_low'
}

/** The state of one row: its value, whether it is at its default and whether a row it depends on greys it out. */
export function rowState(row: LayoutRow, ctx: RowContext): RowState {
  const { value, isDefault } = valueAndDefault(row, ctx)
  const tab = tabOf(row)
  const sameTab = tab ? SETTINGS_LAYOUT[tab].flatMap((section) => section.rows) : []
  const dimmed = isDimmed(row, (id) => {
    const other = sameTab.find((r) => r.id === id)
    if (!other) return ''
    const read = valueAndDefault(other, ctx).value
    return typeof read === 'number' ? String(read) : read
  })
  return { value, isDefault, dimmed }
}

/**
 * How many settings of a tab differ from their default: the rows the page marks as changed (`rowState`: title settings
 * and launch options), and on Advanced the definitions no row shows (not the launch-only ones). Paths and buttons never
 * count; nor do the window's own rows (language, theme, interface size): they apply at once, where the count says
 * "applies at next start", and Reset leaves them.
 */
export function tabModifiedCount(tab: SettingsTabId, ctx: RowContext): number {
  let count = 0
  for (const section of SETTINGS_LAYOUT[tab]) {
    for (const row of section.rows) {
      if (row.source.kind !== 'app' && hasPlace(row, ctx) && !valueAndDefault(row, ctx).isDefault) count++
    }
  }
  if (tab === 'advanced') {
    count += unplacedDefinitions([...ctx.definitions]).filter((definition) => {
      const value = shownSetting(definition.key, ctx)
      return !definition.launchOnly && value !== 'default' && value !== knownDefault(definition)
    }).length
  }
  return count
}

/** Lowercase, accents, other combining marks and hyphens removed: "Détail" and "detail", "V-Sync" and "vsync" compare equal. */
export function fold(text: string): string {
  return text
    .normalize('NFD')
    .replace(/[\p{M}-]/gu, '')
    .toLowerCase()
}

/** Whether a text holds the query (`fold`: case, accents and hyphens ignored); a blank one is held by none. */
export function matches(query: string, text: string): boolean {
  const needle = fold(query.trim())
  return needle !== '' && fold(text).includes(needle)
}

/**
 * The rows of every tab whose label or hint holds the query (case, accents and hyphens ignored), in nav order; only
 * the tabs with a hit. A blank query has no hits.
 */
export function searchRows(
  query: string,
  label: (row: LayoutRow) => string,
  hint: (row: LayoutRow) => string,
  /** Rows the layout does not hold (the definitions no row places), after the tab's own. */
  extra: Partial<Record<SettingsTabId, LayoutRow[]>> = {},
): { tab: SettingsTabId; rows: LayoutRow[] }[] {
  const hits: { tab: SettingsTabId; rows: LayoutRow[] }[] = []
  for (const tab of TABS) {
    const rows = [...SETTINGS_LAYOUT[tab].flatMap((section) => section.rows), ...(extra[tab] ?? [])].filter(
      (row) => matches(query, label(row)) || matches(query, hint(row)),
    )
    if (rows.length > 0) hits.push({ tab, rows })
  }
  return hits
}

/** The definition a setting row stands for; none for a row of another kind. */
export function definitionOfRow(row: LayoutRow, definitions: readonly Definition[]): Definition | undefined {
  const source = row.source
  return source.kind === 'setting' ? definitions.find((d) => d.key === source.key) : undefined
}

/**
 * The name a settings row shows: the locale files' text, else (a setting a newer game has, which they do not know yet)
 * the backend's English label. The row, the search and the recommended-settings card all read it here.
 */
export function rowLabel(row: LayoutRow, definitions: readonly Definition[]): string {
  return tId(row.label, definitionOfRow(row, definitions)?.label ?? row.label)
}

/** The hint a settings row shows: the locale files' text, else the backend's English description; '' when none. */
export function rowHint(row: LayoutRow, definitions: readonly Definition[]): string {
  return row.hint ? tId(row.hint, definitionOfRow(row, definitions)?.description ?? row.hint) : ''
}

/** A setting's name by its key (a recommended-settings line has no row): the same text `rowLabel` gives its row. */
export function settingLabel(key: string, definitions: readonly Definition[]): string {
  return tId(`setting.${key}.label`, definitions.find((d) => d.key === key)?.label ?? key)
}

/**
 * What search matches: the text the row shows, but never an id. A name or hint that fell back to its own message id
 * (nothing knows the setting) is not text the player can see, so it matches nothing.
 */
export function searchText(shown: string, id: string | undefined): string {
  return shown === id ? '' : shown
}

/** The words the title's own settings go up by, in order. */
const LADDER = ['off', 'very low', 'low', 'medium', 'high', 'very high', 'ultra']

/** Whether a definition's choices go one way, from the least to the most: numbers that grow, or the words of LADDER. */
function isLadder({ choices }: Definition): boolean {
  if (choices.length < 3 || choices.length > 13) return false
  const words = choices.map((choice) => LADDER.indexOf(choice))
  // "off" is the bottom of a scale of numbers too.
  const numbers = choices.map((choice, i) =>
    choice === 'off' && i === 0 ? -Infinity : /^[-+]?\d+(\.\d+)?[%x]?$/.test(choice) ? parseFloat(choice) : NaN,
  )
  const grows = (steps: number[]): boolean => steps.every((step, i) => i === 0 || step > (steps[i - 1] ?? Infinity))
  return (words.every((at) => at >= 0) && grows(words)) || (!numbers.some(Number.isNaN) && grows(numbers))
}

/**
 * A definition no row places, as a row: a switch for Off / On (three segments when the title's own default is not
 * known, as neither would be true), a stepper for choices that go one way, a list for any other.
 */
export function definitionRow(definition: Definition): LayoutRow {
  const stem = `setting.${definition.key}`
  const switchLike = definition.choices.length > 0 && definition.choices.every((c) => c === 'off' || c === 'on')
  return {
    id: definition.key,
    source: { kind: 'setting', key: definition.key },
    control: switchLike
      ? knownDefault(definition)
        ? 'switch'
        : 'segmented'
      : isLadder(definition)
        ? 'stepper'
        : 'select',
    label: `${stem}.label` as MessageId,
    hint: `${stem}.hint` as MessageId,
  }
}

/**
 * The sections of Advanced: the rows of each, then the definitions no row places, each under the heading that names it
 * (`LayoutSection.keys`). One no heading names comes last, under one of its own: nothing the game has is left out. A
 * heading with nothing under it is; the untested ones have their fold, a launch-only one its row elsewhere.
 */
export function advancedSections(definitions: readonly Definition[]): LayoutSection[] {
  const left = new Map(
    unplacedDefinitions([...definitions])
      .filter((definition) => !definition.advanced && !definition.launchOnly)
      .map((definition) => [definition.key, definitionRow(definition)]),
  )
  const named = SETTINGS_LAYOUT.advanced.map((section) => ({
    ...section,
    rows: [
      ...section.rows,
      ...(section.keys ?? []).flatMap((key) => {
        const row = left.get(key)
        left.delete(key)
        return row ? [row] : []
      }),
    ],
  }))
  const other: LayoutSection = { id: 'other', title: 'settings.advanced.section.other', rows: [...left.values()] }
  return [...named, other].filter((section) => section.rows.length > 0)
}

/** The definitions the backend keeps on its "untested" page (their effect has not been checked). */
export function untestedDefinitions(definitions: readonly Definition[]): Definition[] {
  return definitions.filter((definition) => definition.advanced)
}

/** The five groups of the mockup's fold: the key prefixes each takes, in the order the rules are tried. */
const UNTESTED_GROUPS: { id: string; title: MessageId; prefixes: string[] }[] = [
  {
    id: 'shadows',
    title: 'settings.untested.group.shadows',
    prefixes: ['shadow_', 'directional_', 'local_shadow', 'rt_', 'bvh_', 'world_height_shadow'],
  },
  {
    id: 'lighting',
    title: 'settings.untested.group.lighting',
    prefixes: [
      'global_illumination',
      'lighting_',
      'subsurface_',
      'volumetrics_',
      'alpha_transmission',
      'lens_flares',
      'timecycle',
    ],
  },
  {
    id: 'water',
    title: 'settings.untested.group.water',
    prefixes: ['water_', 'mirror_', 'reflection_', 'ssro_'],
  },
  {
    id: 'detail',
    title: 'settings.untested.group.detail',
    prefixes: ['texture_', 'decoration_', 'grass_', 'small_cull', 'people_', 'imposter_'],
  },
  {
    id: 'world',
    title: 'settings.untested.group.world',
    prefixes: [
      'desired_fps',
      'graphics_quality_preset',
      'particle_',
      'tessellation',
      'async_compute',
      'damage_',
      'decal_',
      'deepsurface_',
      'fur_',
      'hair_',
      'object_detail',
      'pom_',
      'sharpen_',
      'transfer_',
      'tree_',
      'vehicle_',
      'weapon_',
      'map_',
      'vrs_',
    ],
  },
]

/** The order the groups are shown in (the mockup's). */
const GROUP_ORDER = ['world', 'shadows', 'lighting', 'water', 'detail']

/**
 * The untested definitions in the mockup's five groups (a fixed table of key prefixes): every key lands in exactly one
 * group, a key no prefix knows in `other`, which is last. Groups with no key are left out; the order of the
 * definitions is kept inside a group.
 */
export function untestedGroups(untested: readonly Definition[]): { id: string; title: MessageId; keys: string[] }[] {
  const byId = new Map<string, string[]>()
  const other: string[] = []
  for (const { key } of untested) {
    const group = UNTESTED_GROUPS.find(({ prefixes }) => prefixes.some((prefix) => key.startsWith(prefix)))
    if (!group) other.push(key)
    else byId.set(group.id, [...(byId.get(group.id) ?? []), key])
  }
  const result = GROUP_ORDER.flatMap((id) => {
    const keys = byId.get(id)
    const group = UNTESTED_GROUPS.find((g) => g.id === id)
    return keys && group ? [{ id, title: group.title, keys }] : []
  })
  if (other.length > 0) result.push({ id: 'other', title: 'settings.untested.group.other', keys: other })
  return result
}

/** A choice as the page shows it: the value written to the file or the config, and its text. */
export interface Choice {
  value: string
  label: string
  /** Shown but not offered, `title` saying why (Intel XeSS frame generation's 3× and up off Intel cards). */
  disabled?: boolean
  title?: string
  /** In a list: the heading it stands under, and a word beside it (`sizeChoices`). */
  group?: string
  note?: string
}

/** The settings whose choices the game lists from the most to the least. */
const FINEST_FIRST: ReadonlySet<string> = new Set(['upscaler_mode', 'texture_detail'])

/**
 * The choices of a `stepper` row, from the least to the most: "Auto" first when the default is the title's own and not
 * known here.
 */
export function stepChoices(key: string, definitions: readonly Definition[], current?: string): Choice[] {
  const choices = settingChoices(key, definitions, current)
  if (!FINEST_FIRST.has(key)) return choices
  const auto = choices.filter((choice) => choice.value === 'default')
  return [...auto, ...choices.filter((choice) => choice.value !== 'default').reverse()]
}

/**
 * Where "Auto" stands among a stepper's choices, for its first step: the title's default when its description gives it
 * and it is one of them, else the first after "Auto".
 */
export function stepFromAuto(choices: readonly Choice[], definition: Definition | undefined): string | undefined {
  const known = definitionDefault(definition)
  const same = known === null ? undefined : choices.find(({ value }) => Number(value) === known)
  return (same ?? choices.find(({ value }) => value !== 'default'))?.value
}

/**
 * The choices of a `setting` row, each with its translated text: the definition's, after "Auto" when the default is the
 * title's own (a default that is known is one of the choices: `shownChoice`).
 */
export function settingChoices(key: string, definitions: readonly Definition[], current?: string): Choice[] {
  const definition = definitions.find((d) => d.key === key)
  const values = [...(knownDefault(definition) ? [] : ['default']), ...(definition?.choices ?? [])]
  if (current !== undefined && !values.includes(current)) values.push(current)
  return values.map((value) => ({
    value,
    label: tId(choiceId(key, value), value === 'default' ? t('settings.option.auto') : value),
  }))
}

/** What a slider shows next to it for a value (the mockup's formats; gamma is the title's own formula). */
export function sliderText(row: LayoutRow, value: number): string {
  switch (row.id) {
    case 'gamma':
      // settings.rs: "gamma x 0.0533 + 1.6", 2.4 at the title's default of 15.
      return (value * 0.0533 + 1.6).toFixed(2)
    case 'motion_blur_scale':
      return `${value.toFixed(2)}×`
    case 'upscaler_sharpening':
      return value === 0 ? tId(choiceId('upscaler_sharpening', 'off'), 'off') : value.toFixed(value < 0.1 ? 2 : 1)
    default:
      return String(value)
  }
}

/**
 * Where a `setting` slider sits while its key is not in the file: the definition's own default. The layer's text
 * (`defaultDetail`: `off` for the sharpening) or, for a field of the title's, the number its description gives
 * ("the title's default of 15", "the title's default is 16").
 */
function definitionDefault(definition: Definition | undefined): number | null {
  if (!definition) return null
  const detail = definition.defaultDetail
  if (detail === 'off' && definition.choices.includes('off')) return 0
  if (detail !== null && detail.trim() !== '' && Number.isFinite(Number(detail))) return Number(detail)
  const described = /default (?:of|is) (-?\d+(?:\.\d+)?)/.exec(definition.description)
  return described ? Number(described[1]) : null
}

/** The number a `setting` slider shows for the file's text; a key that is not in the file shows the definition's default. */
export function settingSliderValue(row: LayoutRow, text: string, definition: Definition | undefined): number {
  const number = Number(text)
  if (text !== 'default' && Number.isFinite(number)) return number
  if (text === 'off') return 0
  return definitionDefault(definition) ?? row.range?.min ?? 0
}

/**
 * The text to write for a `setting` slider moved to `value`: the nearest value the definition offers (the lower one on a
 * tie), `off` for 0 where it has no `0`. Always the step that was chosen: `default` is only ever written by a reset.
 */
export function settingSliderText(value: number, definition: Definition | undefined): string {
  const choices = definition?.choices ?? []
  const numeric = choices.map((choice) => ({ choice, number: Number(choice) })).filter((c) => Number.isFinite(c.number))
  if (value === 0 && choices.includes('off') && !choices.includes('0')) return 'off'
  if (numeric.length === 0) return String(value)
  const nearest = numeric.reduce((best, candidate) => {
    const gap = Math.abs(candidate.number - value) - Math.abs(best.number - value)
    return gap < 0 || (gap === 0 && candidate.number < best.number) ? candidate : best
  })
  return nearest.choice
}
