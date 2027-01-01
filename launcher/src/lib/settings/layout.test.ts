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
  onByItself,
} from './layout'

const TABS = Object.keys(SETTINGS_LAYOUT) as SettingsTabId[]
const rowsOf = (tab: SettingsTabId): LayoutRow[] => SETTINGS_LAYOUT[tab].flatMap((section) => section.rows)
const allRows = TABS.flatMap((tab) => rowsOf(tab).map((row) => ({ tab, row })))

// The definitions of crates/leonida-game/src/settings.rs: `key: "x"` of a Setting and the first argument of
// untested(...), spelled out or a constant of that file.
const rust = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-game', 'src', 'settings.rs'), 'utf8')
const list = rust.slice(rust.indexOf('pub const SETTINGS'))
const named = new Map([...rust.matchAll(/^pub const (\w+): &str = "([a-z0-9_]+)";/gm)].map((m) => [m[1]!, m[2]!]))
const definitionKeys = [
  ...list.matchAll(/^\s*key: "([a-z0-9_]+)",/gm),
  ...list.matchAll(/^\s*untested\((?:"([a-z0-9_]+)"|([A-Z_]+)),/gm),
].map((m) => m[1] ?? named.get(m[2]!)!)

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
  test('are the mockup’s, without the controls: the keys are set in the game’s own menu (F1)', () => {
    expect(TABS).toEqual(['image', 'display', 'paths', 'launcher', 'advanced'])
  })
  test('hold their sections, in order', () => {
    const titles = Object.fromEntries(TABS.map((tab) => [tab, SETTINGS_LAYOUT[tab].map((s) => s.id)]))
    expect(titles).toEqual({
      image: ['quality', 'smoothness', 'textures', 'post_processing'],
      display: ['screen', 'hdr'],
      paths: ['engine', 'folders', 'in_game', 'driver'],
      launcher: ['appearance', 'behaviour', 'updates'],
      advanced: [
        'engine',
        'memory',
        'smooth',
        'fine_tuning',
        'warp',
        'detail',
        'light',
        'effects',
        'streets',
        'colors',
        'finish',
        'film',
        'wide',
        'menu',
        'sound',
        'camera',
        'overrides',
        'launch_options',
      ],
    })
  })
  test('every section has rows and a title that ends with its id', () => {
    for (const tab of TABS) {
      for (const section of SETTINGS_LAYOUT[tab]) {
        expect(section.rows.length + (section.keys?.length ?? 0), section.id).toBeGreaterThan(0)
        if (tab !== 'advanced') expect(section.keys, section.id).toBeUndefined()
        expect(section.title).toMatch(new RegExp(`^settings\\.(?:\\w+\\.)?section\\.${section.id}$`))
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
  test('the window’s own settings are app rows, all of them on Launcher', () => {
    const app = allRows.filter(({ row }) => row.source.kind === 'app')
    expect(new Set(app.map(({ tab }) => tab))).toEqual(new Set(['launcher']))
    const rows = app.map(({ row }) => row)
    expect(rows.map((r) => r.source.key)).toEqual(['language', 'uiSize', 'theme', 'minimizeWhilePlaying', 'countPlays'])
    expect(rows.find((r) => r.source.key === 'minimizeWhilePlaying')!.control).toBe('switch')
    expect(rows.find((r) => r.source.key === 'countPlays')!.control).toBe('switch')
    expect(rows.find((r) => r.source.key === 'theme')!.control).toBe('themes')
  })
  test('Display mode is a launch row of Display, the game’s default first; HDR is the game’s own setting, the one of F1', () => {
    const display = rowsOf('display')
    expect(display.map((r) => r.id)).toEqual([
      'displayMode',
      'gameDisplay',
      'resolution',
      'frame_rate',
      'totalFrameRate',
      'vsync',
      'sync_interval',
      'gamma',
      'hdr',
      'hdr_brightness',
      'hdr_peak_brightness',
      'hdr_black_level',
      'hdr_paper_white',
    ])
    const mode = display.find((r) => r.id === 'displayMode')
    const hdr = display.find((r) => r.id === 'hdr')
    expect(mode).toMatchObject({ source: { kind: 'launch', key: 'displayMode' }, control: 'segmented' })
    expect(hdr).toMatchObject({ source: { kind: 'setting', key: 'hdr' }, control: 'switch' })
    expect(definitionKeys).toContain('hdr')
    expect(mode!.options!.map((o) => o.value)).toEqual(['default', 'borderless', 'windowed'])
    expect([mode!.hint, hdr!.hint]).toEqual(['settings.graphics.displayMode.hint', 'setting.hdr.hint'])
  })
  test('the trainer menu (F4) is the setting row of Game & Paths › In game, off by default in settings.rs', () => {
    const inGame = SETTINGS_LAYOUT.paths.find((section) => section.id === 'in_game')!.rows
    expect(inGame.map((r) => [r.id, r.source, r.control])).toEqual([
      ['skipIntro', { kind: 'f1', key: 'skip_intro' }, 'switch'],
      ['trainer', { kind: 'setting', key: 'trainer' }, 'switch'],
      ['ultimate_edition', { kind: 'setting', key: 'ultimate_edition' }, 'switch'],
    ])
    expect(definitionKeys).toContain('trainer')
    expect(definitionKeys).toContain('ultimate_edition')
    expect(rust).toMatch(/Target::Trainer => Some\("off"\)/)
  })
  test('an option kept in the F1 menu’s file alone is a switch here and in F1, with the same state by itself', () => {
    const f1 = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-hle', 'src', 'settings', 'extra.rs'), 'utf8')
    const kept = allRows.filter(({ row }) => row.source.kind === 'f1')
    expect(kept.map(({ tab, row }) => [tab, row.id, row.source.key, row.control])).toEqual([
      ['image', 'rayTracing', 'ray_tracing', 'switch'],
      ['display', 'vsync', 'vsync', 'switch'],
      ['paths', 'skipIntro', 'skip_intro', 'switch'],
    ])
    for (const { row } of kept) {
      if (row.source.kind !== 'f1') continue
      const values = onByItself(row.source.key) ? 'ON_OFF' : 'OFF_ON'
      expect(f1).toContain(`Start { key: "${row.source.key}", store: Store::Menu, values: ${values},`)
    }
  })
  test('the detail of textures is with the picture’s quality, seen without scrolling: it is what 8 GB cards lower', () => {
    const rows = SETTINGS_LAYOUT.image.find((section) => section.id === 'quality')!.rows
    expect(rows.slice(0, 4).map((r) => r.id)).toEqual(['console', 'upscaler', 'upscaler_mode', 'texture_detail'])
  })
  test('the other textures are together on Image: the game’s own sharpness (the one of F1), the 16x filtering', () => {
    const rows = SETTINGS_LAYOUT.image.find((section) => section.id === 'textures')!.rows
    expect(rows.map((r) => [r.source, r.control])).toEqual([
      [{ kind: 'setting', key: 'texture_sharpness' }, 'segmented'],
      [{ kind: 'setting', key: 'anisotropic_16' }, 'switch'],
    ])
    expect(rust).toMatch(
      /TEXTURE_SHARPNESS: &\[Choice\] = &\[c\("off", 0\.0\), c\("soft", 1\.0\), c\("full", 2\.0\)\];/,
    )
    expect(rust).toMatch(/Target::TextureSharpness => Some\("full"\)/)
    expect(rust).toMatch(/Target::Anisotropic16 => Some\("on"\)/)
    // The launcher's own option of that name, passed as LEONIDA_MIP_BIAS until 2.2.0, is gone: one row says it.
    const named = allRows.filter(({ row }) => en[row.label as keyof typeof en] === 'Texture sharpness')
    expect(named.map(({ row }) => row.id)).toEqual(['texture_sharpness'])
  })
  test('the two buttons of "Driver and cache" are action rows: no value, no options', () => {
    const driver = SETTINGS_LAYOUT.paths.find((section) => section.id === 'driver')!.rows
    // Before them: how much of what the game keeps on the disk is unpacked textures.
    expect(driver[0]!.source).toEqual({ kind: 'launch', key: 'dstorageCacheGb' })
    // And which of them are made ready before anybody plays.
    expect(driver[1]!.source).toEqual({ kind: 'launch', key: 'texturesAhead' })
    expect(driver[1]!.options!.map((o) => o.value)).toEqual(
      LAUNCH_FIELDS.find((f) => f.key === 'texturesAhead')!.choices,
    )
    // And those the card unpacks itself.
    expect(driver[2]!.source).toEqual({ kind: 'launch', key: 'cardTextures' })
    expect(driver[2]!.options!.map((o) => o.value)).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'cardTextures')!.choices)
    expect(driver.slice(3).map((r) => [r.id, r.source, r.control])).toEqual([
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
  test('option ids end with <id>.option.<slug>, with the slug rule of choiceId', () => {
    const slug = (value: string) => choiceId('x', value).replace('setting.x.choice.', '')
    for (const { row } of allRows) {
      for (const option of row.options ?? []) {
        if (option.label === undefined) continue
        const end = `.${row.id}.option.${option.value === '' ? 'auto' : slug(option.value)}`
        expect(option.label.endsWith(end), option.label).toBe(true)
      }
    }
  })
  test('the options carry the values the backend accepts', () => {
    const byId = Object.fromEntries(allRows.map(({ row }) => [row.id, row]))
    const values = (id: string) => byId[id]!.options!.map((o) => o.value)
    // PS5 Pro is no console the backend knows: the Series X with one line of settings.ini (`graphicsPreset`).
    expect(values('console')).toEqual([...LAUNCH_FIELDS.find((f) => f.key === 'console')!.choices!, 'ps5-pro'])
    expect(values('dlssPreset')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'dlssPreset')!.choices)
    expect(values('displayMode')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'displayMode')!.choices)
    expect(values('totalFrameRate')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'totalFrameRate')!.choices)
    expect(values('workers')).toEqual(LAUNCH_FIELDS.find((f) => f.key === 'subrenderWorkers')!.choices)
    expect(values('language')).toEqual(['', 'en', 'fr', 'es', 'pt', 'de', 'ru'])
    expect(values('uiSize')).toEqual(['auto', '90', '100', '115', '130'])
    // Every size the game has, in its order: one chosen in F1 has its name here too.
    const sizes = /key: "resolution",[\s\S]*?choices: &\[([\s\S]*?)\n {8}\]/.exec(list)![1]!
    expect(values('resolution')).toEqual(['default', ...[...sizes.matchAll(/c\("(\w+)"/g)].map((m) => m[1]!)])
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
  test('the rows another one switches off', () => {
    const dimmed = allRows.filter(({ row }) => row.dimWhen !== undefined).map(({ row }) => row.id)
    expect(dimmed).toEqual([
      'upscaler_mode',
      'upscaler_sharpening',
      'dlss_rr',
      'raw_reflections',
      'fsr_rr',
      'dlssPreset',
      'frame_generator',
      'motion_blur_limit',
      'motion_blur_scale',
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
    const rows = Object.fromEntries(rowsOf('image').map((r) => [r.id, r]))
    for (const upscaler of ['default', 'off', 'dlss', 'fsr', 'dittosr', 'xess']) {
      for (const frame_generation of ['default', 'off', '2x', '6x']) {
        for (const frame_generator of ['default', 'dlss', 'fsr', 'mvfg', 'ditto']) {
          const values: Record<string, string> = { upscaler, frame_generation, frame_generator }
          for (const id of [
            'upscaler_mode',
            'upscaler_sharpening',
            'dlssPreset',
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

describe('the headings of Advanced', () => {
  const keyed = SETTINGS_LAYOUT.advanced.flatMap((section) => section.keys ?? [])

  test('name keys settings.rs has, each once, that no row shows', () => {
    const unplaced = new Set(unplacedDefinitions(definitionKeys.map(def)).map((d) => d.key))
    expect(new Set(keyed).size).toBe(keyed.length)
    for (const key of keyed) expect(unplaced.has(key), key).toBe(true)
  })
  test('are those of the game’s F1 menu, in its words', () => {
    const f1 = (lang: string) =>
      (
        JSON.parse(readFileSync(join(process.cwd(), '..', 'locales', `${lang}.json`), 'utf8')) as {
          messages: Record<string, string>
        }
      ).messages
    const own = ['engine', 'overrides', 'launch_options']
    const headings = [...SETTINGS_LAYOUT.advanced, ...SETTINGS_LAYOUT.display]
      .filter((section) => section.id !== 'screen' && !own.includes(section.id))
      .map((section) => [section.title, `look.section.${section.id === 'fine_tuning' ? 'engine' : section.id}`])
    expect(headings).toHaveLength(16)
    for (const [lang, table] of Object.entries({ en, fr, de, es, 'pt-BR': pt, ru } as Record<string, object>)) {
      const words = f1(lang)
      for (const [title, id] of headings)
        expect((table as Record<string, string>)[title!], `${lang}: ${id}`).toBe(words[id!])
    }
  })
  test('hold what F1 has under the same one', () => {
    const look = readFileSync(
      join(process.cwd(), '..', 'crates', 'leonida-hle', 'src', 'settings', 'look.rs'),
      'utf8',
    ).replace(/\s+/g, ' ')
    for (const { id, keys } of SETTINGS_LAYOUT.advanced) {
      for (const key of keys ?? []) {
        const of = new RegExp(`"look\\.section\\.${id}", ?&\\[([^\\]]*)\\]`).exec(look)?.[1]
        expect(of, `${id}: ${key}`).toContain(`"${key}"`)
      }
    }
  })
})

describe('unplacedDefinitions', () => {
  test('returns exactly the definitions no row names, save those of NOT_LISTED', () => {
    // NOT_LISTED: DLSS 5's keys, shown by their own section in Image (DlssNrSection) or left to F1.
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

  test('every row says what it does, for the help card', () => {
    for (const { tab, row } of allRows) expect(en[row.hint as keyof typeof en], `${tab}/${row.id}`).toBeTruthy()
  })
  test('every id the data references is in the six languages', () => {
    for (const id of referenced()) {
      for (const [lang, table] of Object.entries(tables)) expect(Object.hasOwn(table, id), `${lang}: ${id}`).toBe(true)
    }
  })
  test('the texts of a row are those of its setting, or named after its id', () => {
    for (const { row } of allRows) {
      if (row.source.kind === 'setting') {
        // The setting's own name is "Mode", which says too little among the other rows.
        const label = row.id === 'upscaler_mode' ? 'settings.image.mode' : `setting.${row.source.key}.label`
        expect(row.label).toBe(label)
        expect(row.hint).toBe(`setting.${row.source.key}.hint`)
        if (row.off) expect(row.off).toBe(`setting.${row.source.key}.off`)
      } else {
        const stem = row.label.replace(/\.label$/, '')
        expect(stem).toMatch(new RegExp(`^settings\\.\\w+\\.${row.id}$`))
        if (row.hint) expect(row.hint).toBe(`${stem}.hint`)
        if (row.off) expect(row.off).toBe(`${stem}.off`)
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
  test('Display mode says that Game default keeps the game’s own choice and a choice here wins', () => {
    expect(en['settings.graphics.displayMode.option.default']).toBe('Game default')
    expect(en['settings.graphics.displayMode.hint']).toBe(
      '“Game default” keeps the choice you make in the game (F1 or Alt+Enter). “Borderless” or “Windowed” here always wins over it. Applies at the next start.',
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
