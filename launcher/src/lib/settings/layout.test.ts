import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import type { Definition } from '../backend/types'
import de from '../i18n/locales/de.json'
import en from '../i18n/locales/en.json'
import es from '../i18n/locales/es.json'
import fr from '../i18n/locales/fr.json'
import pt from '../i18n/locales/pt.json'
import ru from '../i18n/locales/ru.json'
import { choiceId } from './choices'
import { LAUNCH_FIELDS, PATH_FIELDS } from './fields'
import { getFieldDimState } from './rules'
import {
  NOT_LISTED,
  SETTINGS_LAYOUT,
  isDimmed,
  unplacedDefinitions,
  type FieldSource,
  type LayoutRow,
  type SettingsTabId,
} from './layout'

const TABS = Object.keys(SETTINGS_LAYOUT) as SettingsTabId[]
const rowsOf = (tab: SettingsTabId): LayoutRow[] => SETTINGS_LAYOUT[tab].flatMap((section) => section.rows)
const allRows = TABS.flatMap((tab) => rowsOf(tab).map((row) => ({ tab, row })))

// The definitions of crates/leonida-game/src/settings.rs: `key: "x"` of a Setting and the first argument of untested("x", ...).
const rust = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-game', 'src', 'settings.rs'), 'utf8')
const definitionKeys = [
  ...rust.matchAll(/^\s*key: "([a-z0-9_]+)",/gm),
  ...rust.matchAll(/^\s*untested\("([a-z0-9_]+)",/gm),
].map((m) => m[1]!)

const def = (key: string): Definition => ({
  key,
  label: key,
  description: '',
  choices: [],
  defaultDetail: null,
  advanced: false,
  launchOnly: false,
})
const sameSource = (a: FieldSource, b: FieldSource) => a.kind === b.kind && a.key === b.key

describe('the tabs', () => {
  test('are the mockup’s, without Keybinds: the keys are set in the game’s own menu (F1)', () => {
    expect(TABS).toEqual(['graphics', 'upscaling', 'paths', 'advanced'])
  })
  test('hold the sections of the mockup, in order', () => {
    const titles = Object.fromEntries(TABS.map((tab) => [tab, SETTINGS_LAYOUT[tab].map((s) => s.id)]))
    expect(titles).toEqual({
      graphics: ['display', 'image', 'post_processing'],
      upscaling: ['upscaling', 'frame_generation'],
      paths: ['language', 'in_game', 'appearance', 'folders', 'driver'],
      advanced: ['engine', 'editions', 'launch_options'],
    })
  })
  test('every section has rows and a title id', () => {
    for (const tab of TABS) {
      for (const section of SETTINGS_LAYOUT[tab]) {
        expect(section.rows.length).toBeGreaterThan(0)
        expect(section.title).toBe(`settings.${tab}.section.${section.id}`)
      }
    }
  })
})

describe('the rows', () => {
  test('a setting row names a definition of settings.rs', () => {
    const settingRows = allRows.filter(({ row }) => row.source.kind === 'setting')
    expect(settingRows.length).toBeGreaterThan(10)
    for (const { row } of settingRows) expect(definitionKeys, row.id).toContain(row.source.key)
  })
  test('the definitions are found in the Rust source (the contract test reads something)', () => {
    expect(definitionKeys.length).toBeGreaterThan(80)
    expect(definitionKeys).toContain('frame_generator')
    expect(definitionKeys).toContain('texture_level_bias')
  })
  test('no source is placed twice and row ids are unique inside a tab', () => {
    const seen: FieldSource[] = []
    for (const { row } of allRows) {
      expect(
        seen.some((s) => sameSource(s, row.source)),
        `${row.source.kind}:${row.source.key}`,
      ).toBe(false)
      seen.push(row.source)
    }
    for (const tab of TABS) {
      const ids = rowsOf(tab).map((r) => r.id)
      expect(new Set(ids).size).toBe(ids.length)
    }
  })
  test('language, UI size and theme are app rows', () => {
    const app = rowsOf('paths').filter((r) => r.source.kind === 'app')
    expect(app.map((r) => r.source.key)).toEqual(['language', 'uiSize', 'theme'])
    expect(app.find((r) => r.source.key === 'theme')!.control).toBe('themes')
  })
  test('Display mode and HDR are segmented launch rows of Graphics › Display, after the preset, Game default first', () => {
    const display = SETTINGS_LAYOUT.graphics.find((section) => section.id === 'display')!.rows
    expect(display.slice(0, 3).map((r) => r.id)).toEqual(['console', 'displayMode', 'hdr'])
    const [, mode, hdr] = display
    expect(mode).toMatchObject({ source: { kind: 'launch', key: 'displayMode' }, control: 'segmented' })
    expect(hdr).toMatchObject({ source: { kind: 'launch', key: 'hdr' }, control: 'segmented' })
    expect(mode!.options!.map((o) => o.value)).toEqual(['default', 'borderless', 'windowed'])
    expect(hdr!.options!.map((o) => o.value)).toEqual(['default', 'on', 'off'])
    expect([mode!.hint, hdr!.hint]).toEqual(['settings.graphics.displayMode.hint', 'settings.graphics.hdr.hint'])
  })
  test('the trainer menu (F4) is the setting row of Game & Paths › In game, off by default in settings.rs', () => {
    const inGame = SETTINGS_LAYOUT.paths.find((section) => section.id === 'in_game')!.rows
    expect(inGame.map((r) => [r.id, r.source, r.control])).toEqual([
      ['trainer', { kind: 'setting', key: 'trainer' }, 'segmented'],
    ])
    expect(definitionKeys).toContain('trainer')
    expect(rust).toMatch(/Target::Trainer => Some\("off"\)/)
  })
  test('the two buttons of "Driver and cache" are action rows: no value, no options', () => {
    const driver = SETTINGS_LAYOUT.paths.find((section) => section.id === 'driver')!.rows
    expect(driver.map((r) => [r.id, r.source, r.control])).toEqual([
      ['nvProfile', { kind: 'action', key: 'nvProfile' }, 'button'],
      ['clearCache', { kind: 'action', key: 'clearCache' }, 'button'],
    ])
  })
  test('a launch or app row with a list of choices carries its options; a setting row takes them from its definition', () => {
    for (const { tab, row } of allRows) {
      const hasList = ['segmented', 'select'].includes(row.control)
      if (row.source.kind === 'setting') expect(row.options, `${tab}/${row.id}`).toBeUndefined()
      else if (hasList) expect(row.options?.length ?? 0, `${tab}/${row.id}`).toBeGreaterThan(1)
      else expect(row.options, `${tab}/${row.id}`).toBeUndefined()
    }
  })
  test('option ids follow settings.<tab>.<id>.option.<slug> with the slug rule of choiceId, and are in the six languages', () => {
    const slug = (value: string) => choiceId('x', value).replace('setting.x.choice.', '')
    for (const { tab, row } of allRows) {
      for (const option of row.options ?? []) {
        if (option.label === undefined) continue
        expect(option.label).toBe(
          `settings.${tab}.${row.id}.option.${option.value === '' ? 'auto' : slug(option.value)}`,
        )
      }
    }
  })
  test('the options carry the values the backend accepts', () => {
    const byId = Object.fromEntries(allRows.map(({ row }) => [row.id, row]))
    const values = (id: string) => byId[id]!.options!.map((o) => o.value)
    // PS5 Pro is no console the backend knows: the Series X with one line of settings.ini (`graphicsPreset`).
    expect(values('console')).toEqual([...LAUNCH_FIELDS.find((f) => f.key === 'console')!.choices!, 'ps5-pro'])
    expect(values('dlssPreset')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'dlssPreset')!.choices)
    expect(values('dlssInt8')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'dlssInt8')!.choices)
    expect(values('rt')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'rt')!.choices)
    expect(values('displayMode')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'displayMode')!.choices)
    expect(values('hdr')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'hdr')!.choices)
    expect(values('workers')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'subrenderWorkers')!.choices)
    expect(values('language')).toEqual(['', 'en', 'fr', 'es', 'pt', 'de', 'ru'])
    expect(values('uiSize')).toEqual(['auto', '90', '100', '115', '130'])
    expect(values('resolution')[0]).toBe('default')
  })
})

describe('dependencies', () => {
  const conditionsOf = (row: LayoutRow) =>
    row.dimWhen === undefined ? [] : Array.isArray(row.dimWhen) ? row.dimWhen : [row.dimWhen]

  test('every dimWhen.id names a row of the same tab, and a dimmed row has an off text', () => {
    for (const tab of TABS) {
      const ids = rowsOf(tab).map((r) => r.id)
      for (const row of rowsOf(tab)) {
        for (const condition of conditionsOf(row)) expect(ids, `${tab}/${row.id}`).toContain(condition.id)
        expect(row.off !== undefined, `${tab}/${row.id}`).toBe(row.dimWhen !== undefined)
      }
    }
  })
  test('the dimmed rows are the ones of the mockup', () => {
    const dimmed = allRows.filter(({ row }) => row.dimWhen !== undefined).map(({ row }) => row.id)
    expect(dimmed).toEqual([
      'motion_blur_limit',
      'motion_blur_scale',
      'upscaler_mode',
      'upscaler_sharpening',
      'dlssPreset',
      'dlssInt8',
      'frame_generator',
    ])
  })
  test('isDimmed: one value, a list of values, a boolean, several conditions', () => {
    const rows = Object.fromEntries(allRows.map(({ row }) => [row.id, row]))
    expect(isDimmed(rows.motion_blur_limit!, (id) => ({ motion_blur: 'off' })[id]!)).toBe(true)
    expect(isDimmed(rows.motion_blur_limit!, (id) => ({ motion_blur: 'on' })[id]!)).toBe(false)
    expect(isDimmed(rows.dlssPreset!, (id) => ({ upscaler: 'fsr' })[id]!)).toBe(true)
    expect(isDimmed(rows.dlssPreset!, (id) => ({ upscaler: 'dlss' })[id]!)).toBe(false)
    const onSwitch: LayoutRow = { ...rows.reflex!, dimWhen: { id: 'switch', is: false } }
    expect(isDimmed(onSwitch, () => false)).toBe(true)
    expect(isDimmed(onSwitch, () => true)).toBe(false)
    // The MFG Unlocker switch is never dimmed: turning it on selects DLSS frame generation itself.
    expect(rows.useMfgUnlocker!.dimWhen).toBeUndefined()
    expect(isDimmed(rows.reflex!, () => 'off')).toBe(false)
  })
  test('the layout dims the Upscaling rows exactly where the legacy rules (getFieldDimState) do', () => {
    const rows = Object.fromEntries(rowsOf('upscaling').map((r) => [r.id, r]))
    for (const upscaler of ['default', 'off', 'dlss', 'fsr', 'dittosr']) {
      for (const frame_generation of ['default', 'off', '2x', '6x']) {
        for (const frame_generator of ['default', 'dlss', 'fsr', 'mvfg', 'ditto']) {
          const values: Record<string, string> = { upscaler, frame_generation, frame_generator }
          for (const id of [
            'upscaler_mode',
            'upscaler_sharpening',
            'dlssPreset',
            'dlssInt8',
            'frame_generator',
            'useMfgUnlocker',
          ]) {
            expect(
              isDimmed(rows[id]!, (name) => values[name]!),
              `${id} ${JSON.stringify(values)}`,
            ).toBe(getFieldDimState(id, values).disabled)
          }
        }
      }
    }
  })
})

describe('unplacedDefinitions', () => {
  test('returns exactly the definitions no row names, save those of NOT_LISTED', () => {
    // NOT_LISTED: DLSS 5's keys, shown by their own section in Upscaling (DlssNrSection) or left to F1.
    const placed = new Set([
      ...NOT_LISTED,
      ...allRows
        .filter(({ row }) => row.source.kind === 'setting' || row.source.kind === 'launch')
        .map(({ row }) => row.source.key),
    ])
    const everything = definitionKeys.map(def)
    const unplaced = unplacedDefinitions(everything).map((d) => d.key)
    expect(unplaced).toEqual(definitionKeys.filter((k) => !placed.has(k)))
    expect(unplaced.length + definitionKeys.filter((k) => placed.has(k)).length).toBe(definitionKeys.length)
  })
  test('nothing the engine has disappears: upscaler and generator choices stay in their rows, the other settings.rs keys come back', () => {
    const unplaced = unplacedDefinitions(definitionKeys.map(def)).map((d) => d.key)
    for (const key of [
      'language',
      'hud_placement',
      'hud_scale',
      'exposure',
      'nvapi_cvv',
      'first_person',
      'texture_quality',
      'vrs_enabled',
    ]) {
      expect(unplaced).toContain(key)
    }
    for (const key of ['upscaler', 'frame_generator', 'frame_generation', 'resolution', 'taa'])
      expect(unplaced).not.toContain(key)
  })
  test('NOT_LISTED names keys settings.rs has, and none that a row shows', () => {
    const shown = new Set(allRows.map(({ row }) => ('key' in row.source ? row.source.key : row.id)))
    for (const key of NOT_LISTED) {
      expect(definitionKeys, key).toContain(key)
      expect(shown.has(key), key).toBe(false)
    }
  })
  test('keeps the order and the objects it is given', () => {
    const a = def('first_person')
    const b = def('frame_rate')
    const c = def('exposure')
    expect(unplacedDefinitions([a, b, c])).toEqual([a, c])
    expect(unplacedDefinitions([a, b, c])[0]).toBe(a)
  })
})

describe('texts', () => {
  const tables = { en, fr, de, es, pt, ru } as Record<string, Record<string, string>>
  const referenced = (): string[] => {
    const ids: string[] = []
    for (const { row } of allRows) {
      ids.push(row.label)
      if (row.hint) ids.push(row.hint)
      if (row.off) ids.push(row.off)
      for (const option of row.options ?? []) if (option.label) ids.push(option.label)
    }
    for (const tab of TABS) for (const section of SETTINGS_LAYOUT[tab]) ids.push(section.title)
    return ids
  }

  test('every id the data references is in the six languages', () => {
    for (const id of referenced()) {
      for (const [lang, table] of Object.entries(tables)) expect(Object.hasOwn(table, id), `${lang}: ${id}`).toBe(true)
    }
  })
  test('ids follow the naming of the brief', () => {
    for (const { tab, row } of allRows) {
      if (row.source.kind === 'setting') {
        expect(row.label).toBe(`setting.${row.source.key}.label`)
        expect(row.hint).toBe(`setting.${row.source.key}.hint`)
        if (row.off) expect(row.off).toBe(`setting.${row.source.key}.off`)
      } else {
        expect(row.label).toBe(`settings.${tab}.${row.id}.label`)
        if (row.hint) expect(row.hint).toBe(`settings.${tab}.${row.id}.hint`)
        if (row.off) expect(row.off).toBe(`settings.${tab}.${row.id}.off`)
      }
    }
  })
  test('French keeps its typography: no plain space before : ; ? !, no narrow no-break space, ’ for apostrophes', () => {
    for (const [id, text] of Object.entries(fr)) {
      expect(text, id).not.toMatch(/ [:;?!]/)
      expect(text, id).not.toMatch(/\u202f/)
      expect(text, id).not.toMatch(/'/)
    }
  })
  test('French texts the mockup gives', () => {
    expect(fr['setting.texture_detail.hint']).toBe('Plus bas, il économise la mémoire des cartes de 8\u00a0Go')
    expect(fr['setting.sync_interval.hint']).toBe(
      'Rafraîchissements d’écran par image, sans limite d’images par seconde\u00a0: 1 = 60\u00a0i/s à 60\u00a0Hz, 2 = 30\u00a0i/s',
    )
    expect(en['setting.upscaler_mode.off']).toBe('Only when an upscaler is on')
  })
  test('Display mode and HDR say that Game default keeps the game’s own choice and a choice here wins', () => {
    expect(en['settings.graphics.displayMode.option.default']).toBe('Game default')
    expect(en['settings.graphics.displayMode.hint']).toBe(
      '“Game default” keeps the choice you make in the game (F1 or Alt+Enter). “Borderless” or “Windowed” here always wins over it. Applies at the next start.',
    )
    expect(en['settings.graphics.hdr.option.default']).toBe('Game default')
    expect(en['settings.graphics.hdr.hint']).toBe(
      'HDR10 needs Windows HDR on an HDR display; otherwise the game stays SDR. With “Game default” the game decides; “On” or “Off” here always wins. Applies at the next start.',
    )
  })
  test('de, es, pt and ru are empty only where English is empty, for every referenced id', () => {
    for (const id of referenced()) {
      for (const table of [de, es, pt, ru]) {
        expect(table[id as keyof typeof table] === '', id).toBe(en[id as keyof typeof en] === '')
      }
    }
  })
})

describe('fields.ts and the layout agree', () => {
  test('every launch field and path field is placed, with the same texts', () => {
    const placed = (kind: 'launch' | 'path', key: string) =>
      allRows.find(({ row }) => row.source.kind === kind && row.source.key === key)
    for (const field of LAUNCH_FIELDS) {
      const found = placed('launch', field.key)
      expect(found, field.key).toBeDefined()
      expect(field.label).toBe(found!.row.label)
      expect(field.hint).toBe(found!.row.hint)
    }
    for (const field of PATH_FIELDS) {
      const found = placed('path', field.key)
      expect(found, field.key).toBeDefined()
      expect(field.label).toBe(found!.row.label)
      expect(field.hint).toBe(found!.row.hint)
    }
  })
  test('every launch option the layout shows has a launch field (resolution included)', () => {
    const launchKeys = allRows.filter(({ row }) => row.source.kind === 'launch').map(({ row }) => row.source.key)
    expect(LAUNCH_FIELDS.map((f) => f.key).sort()).toEqual([...launchKeys].sort())
  })
})
