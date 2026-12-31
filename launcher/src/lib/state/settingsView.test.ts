import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Config, Definition } from '../backend/types'
import { i18n, t } from '../i18n/index.svelte'
import { NOT_LISTED, SETTINGS_LAYOUT, type LayoutRow, type SettingsTabId } from '../settings/layout'
import { TEST_LAUNCH, testConfig } from './fixtures/testConfig'
import {
  advancedSections,
  definitionRow,
  hasPlace,
  rowState,
  searchRows,
  settingChoices,
  settingSliderText,
  settingSliderValue,
  sliderText,
  tabModifiedCount,
  untestedDefinitions,
  untestedGroups,
  type RowContext,
} from './settingsView'

const TABS = Object.keys(SETTINGS_LAYOUT) as SettingsTabId[]
const rows = TABS.flatMap((tab) => SETTINGS_LAYOUT[tab].flatMap((section) => section.rows))
const row = (id: string): LayoutRow => {
  const found = rows.find((r) => r.id === id)
  if (!found) throw new Error(`no row ${id}`)
  return found
}

function context(
  patch: { config?: Config; values?: Record<string, string>; app?: Partial<RowContext['app']> } = {},
): RowContext {
  return {
    config: patch.config ?? testConfig(),
    values: patch.values ?? {},
    definitions: [],
    defaultLaunch: structuredClone(TEST_LAUNCH),
    app: { language: '', theme: 'sunset', uiSize: 'auto', ...patch.app },
  }
}

afterEach(() => i18n.setLang('en'))

const def = (key: string, extra: Partial<Definition> = {}): Definition => ({
  key,
  label: key,
  description: '',
  choices: [],
  defaultDetail: null,
  advanced: false,
  launchOnly: false,
  ...extra,
})

describe('tabModifiedCount', () => {
  test('every tab counts exactly the rows its markers show as changed', () => {
    const config = testConfig()
    config.launch.console = 'series-s'
    config.launch.subrenderWorkers = 6
    const ctx = context({
      config,
      values: { upscaler: 'dlss', frame_rate: '60', 'menu_style.skip_intro': '1' },
      app: { language: 'fr', theme: 'ocean', uiSize: 1.15 },
    })
    expect(rowState(row('skipIntro'), ctx)).toMatchObject({ value: true, isDefault: false })
    for (const tab of TABS) {
      const marked = SETTINGS_LAYOUT[tab]
        .flatMap((section) => section.rows)
        .filter((r) => r.source.kind !== 'app' && !rowState(r, ctx).isDefault)
      expect(tabModifiedCount(tab, ctx), tab).toBe(marked.length)
    }
  })

  test('the window’s own rows (language, theme, interface size) are not counted: they apply at once and Reset leaves them', () => {
    const ctx = context({ app: { language: 'fr', theme: 'ocean', uiSize: 1.15 } })
    expect(rowState(row('language'), ctx).isDefault).toBe(false)
    expect(tabModifiedCount('launcher', ctx)).toBe(0)
  })

  test('ray tracing is on unless the F1 menu’s file says off', () => {
    for (const [kept, value] of [
      [undefined, true],
      ['1', true],
      ['0', false],
    ] as const) {
      const ctx = context({ values: kept === undefined ? {} : { 'menu_style.ray_tracing': kept } })
      expect(rowState(row('rayTracing'), ctx), String(kept)).toMatchObject({ value, isDefault: value })
      expect(tabModifiedCount('image', ctx), String(kept)).toBe(value ? 0 : 1)
    }
  })

  test('nothing changed counts nothing on any tab', () => {
    for (const tab of TABS) expect(tabModifiedCount(tab, context()), tab).toBe(0)
  })

  test('the tab rows that differ from the default count, settings and launch options alike', () => {
    const config = testConfig()
    config.launch.console = 'series-s'
    config.launch.resolution = '2560x1440'
    const ctx = context({
      config,
      values: { frame_rate: '60', gamma: 'default', motion_blur: 'off', upscaler: 'dlss' },
    })
    // The console, motion blur and the upscaler; then the resolution and the frame-rate cap.
    expect(tabModifiedCount('image', ctx)).toBe(3)
    expect(tabModifiedCount('display', ctx)).toBe(2)
  })

  test('the Advanced tab adds the definitions no row shows (not the launch-only ones) and counts a raw options text once', () => {
    const config = testConfig()
    config.launch.subrenderWorkers = 6
    config.launch.advanced = ' LEONIDA_A=1 '
    const ctx: RowContext = {
      ...context({ config, values: { first_person: 'on', texture_quality: 'high', frame_rate: '60', taa: '1' } }),
      definitions: [
        def('first_person'),
        def('texture_quality', { advanced: true }),
        def('resolution', { launchOnly: true }),
        def('frame_rate'),
      ],
    }
    // subrenderWorkers + raw text + taa (a row) + first_person + texture_quality (not placed)
    expect(tabModifiedCount('advanced', ctx)).toBe(5)
  })

  test('a raw options text of blanks is not a change', () => {
    const config = testConfig()
    config.launch.advanced = '  \n '
    expect(tabModifiedCount('advanced', context({ config }))).toBe(0)
  })
})

describe('a row that does nothing for now has no place', () => {
  const at = (advanced: string, values: Record<string, string> = {}) => {
    const config = testConfig()
    return context({ config: { ...config, launch: { ...config.launch, advanced } }, values })
  }

  test('the sync interval only shows without a frame-rate cap', () => {
    for (const frame_rate of ['default', '30', 'unlimited'])
      expect(hasPlace(row('sync_interval'), at('', { frame_rate }))).toBe(false)
    expect(hasPlace(row('sync_interval'), at('LEONIDA_FRAME_RATE=60'))).toBe(false)
    expect(hasPlace(row('sync_interval'), at('LEONIDA_FRAME_RATE=0'))).toBe(true)
    expect(hasPlace(row('frame_rate'), at(''))).toBe(true)
  })

  test('nor is it counted as changed', () => {
    const values = { sync_interval: '2' }
    expect(tabModifiedCount('display', at('', values))).toBe(0)
    expect(tabModifiedCount('display', at('LEONIDA_FRAME_RATE=0', values))).toBe(1)
  })
})

describe('on a Mac', () => {
  afterEach(() => vi.restoreAllMocks())

  test('what is for Windows or NVIDIA’s cards has no place, nor a setting the game has not there', () => {
    const ctx = { ...context({ values: { reflex: 'boost' } }), definitions: [def('upscaler')] }
    const there = (id: string) => hasPlace(row(id), ctx)
    const ofAPc = [
      'shortcuts',
      'nvProfile',
      'useMfgUnlocker',
      'mfgDll',
      'dlssPreset',
      'gameDisplay',
      'givenZip',
      'reflex',
    ]
    expect(ofAPc.map(there)).toEqual(ofAPc.map(() => true))
    expect(tabModifiedCount('image', ctx)).toBe(1)
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    expect(ofAPc.map(there)).toEqual(ofAPc.map(() => false))
    expect(['upscaler', 'resolution', 'displayMode', 'playtime'].map(there)).toEqual([true, true, true, true])
    expect(tabModifiedCount('image', ctx)).toBe(0)
  })
})

describe('rowState', () => {
  test('a title setting that is not in the file is at its default, a value in the file is changed', () => {
    expect(rowState(row('upscaler'), context())).toMatchObject({ value: 'default', isDefault: true })
    expect(rowState(row('upscaler'), context({ values: { upscaler: 'dlss' } }))).toMatchObject({
      value: 'dlss',
      isDefault: false,
    })
  })

  test('a launch option is changed when it differs from the launcher default', () => {
    const config = testConfig()
    expect(rowState(row('console'), context({ config }))).toMatchObject({ value: 'series-x', isDefault: true })
    config.launch.console = 'series-s'
    expect(rowState(row('console'), context({ config }))).toMatchObject({ value: 'series-s', isDefault: false })
  })

  test('a number option that is empty reads as an empty text and is at its default', () => {
    expect(rowState(row('streamBudget'), context())).toMatchObject({ value: '', isDefault: true })
    const config = testConfig()
    config.launch.streamBudget = 512
    expect(rowState(row('streamBudget'), context({ config }))).toMatchObject({ value: 512, isDefault: false })
  })

  test('the raw launch options count as changed only when they hold more than blanks', () => {
    const config = testConfig()
    config.launch.advanced = '  \n '
    expect(rowState(row('raw'), context({ config })).isDefault).toBe(true)
    config.launch.advanced = 'LEONIDA_X=1'
    expect(rowState(row('raw'), context({ config })).isDefault).toBe(false)
  })

  test('the app rows: language and theme and size are changed from Auto, Sunset and Auto', () => {
    expect(rowState(row('language'), context()).isDefault).toBe(true)
    expect(rowState(row('language'), context({ app: { language: 'fr' } }))).toMatchObject({
      value: 'fr',
      isDefault: false,
    })
    expect(rowState(row('theme'), context({ app: { theme: 'ocean' } }))).toMatchObject({
      value: 'ocean',
      isDefault: false,
    })
    expect(rowState(row('uiSize'), context({ app: { uiSize: 1.15 } }))).toMatchObject({
      value: '115',
      isDefault: false,
    })
    expect(rowState(row('uiSize'), context()).value).toBe('auto')
  })

  test('paths and buttons are never "changed"', () => {
    expect(rowState(row('gameDir'), context()).isDefault).toBe(true)
    expect(rowState(row('clearCache'), context()).isDefault).toBe(true)
  })

  test('motion blur Off dims its limit and strength; any other value does not', () => {
    const off = context({ values: { motion_blur: 'off' } })
    expect(rowState(row('motion_blur_limit'), off).dimmed).toBe(true)
    expect(rowState(row('motion_blur_scale'), off).dimmed).toBe(true)
    expect(rowState(row('motion_blur'), off).dimmed).toBe(false)
    for (const value of ['on', 'default']) {
      const ctx = context({ values: { motion_blur: value } })
      expect(rowState(row('motion_blur_limit'), ctx).dimmed).toBe(false)
    }
  })

  test('two conditions: the generator dims with frame generation off; the MFG Unlocker never dims', () => {
    expect(rowState(row('frame_generator'), context()).dimmed).toBe(true)
    expect(rowState(row('frame_generator'), context({ values: { frame_generation: '2x' } })).dimmed).toBe(false)
    for (const values of [{}, { frame_generation: '2x' }, { frame_generation: '2x', frame_generator: 'fsr' }] as Record<
      string,
      string
    >[]) {
      expect(rowState(row('useMfgUnlocker'), context({ values })).dimmed).toBe(false)
    }
  })
})

describe('searchRows', () => {
  const find = (query: string) =>
    searchRows(
      query,
      (r) => t(r.label),
      (r) => (r.hint ? t(r.hint) : ''),
    )
  const ids = (query: string) => find(query).flatMap((hit) => hit.rows.map((r) => r.id))

  test('finds the motion blur rows with the French text "flou"', () => {
    i18n.setLang('fr')
    expect(ids('flou')).toEqual(['motion_blur', 'motion_blur_limit', 'motion_blur_scale'])
  })

  test('is case and accent insensitive: "detail" finds "Détail des textures", "DÉTAIL" too', () => {
    i18n.setLang('fr')
    expect(ids('detail')).toContain('texture_detail')
    expect(ids('DÉTAIL')).toContain('texture_detail')
    expect(ids('texture detail')).toEqual([])
  })

  test('"vsync" and "V-Sync" find the same rows, each with a name and a text of its own', () => {
    for (const lang of ['en', 'fr', 'es', 'pt', 'de', 'ru'] as const) {
      i18n.setLang(lang)
      for (const query of ['vsync', 'V-Sync']) expect(ids(query), lang).toEqual(['vsync', 'sync_interval'])
      const [vsync, interval] = [row('vsync'), row('sync_interval')]
      expect(t(vsync.label), lang).not.toBe(t(interval.label))
      expect(t(vsync.hint!), lang).not.toBe(t(interval.hint!))
    }
  })

  test.each([
    ['en', 'vertical sync'],
    ['en', 'tearing'],
    ['fr', 'synchro verticale'],
    ['fr', 'tearing'],
    ['fr', 'déchirure'],
    ['de', 'vertikale Synchronisation'],
    ['de', 'tearing'],
    ['es', 'sincronización vertical'],
    ['es', 'tearing'],
    ['pt', 'sincronização vertical'],
    ['pt', 'tearing'],
    ['ru', 'вертикальная синхронизация'],
    ['ru', 'tearing'],
  ] as const)('VSync is found by its name in full and by what it takes away: %s, "%s"', (lang, query) => {
    i18n.setLang(lang)
    expect(ids(query)).toEqual(['vsync'])
  })

  test('looks in the hint as well as the label', () => {
    expect(ids('8 GB cards')).toEqual(['texture_detail'])
  })

  test('spans every tab, in nav order, with only the tabs that have a hit', () => {
    const hits = find('frame')
    expect(hits.map((h) => h.tab)).toEqual(['image', 'display', 'advanced'])
    expect(hits.find((h) => h.tab === 'image')!.rows.map((r) => r.id)).toContain('frame_generation')
    expect(hits.find((h) => h.tab === 'display')!.rows.map((r) => r.id)).toEqual([
      'frame_rate',
      'totalFrameRate',
      'vsync',
      'sync_interval',
    ])
    expect(hits.find((h) => h.tab === 'advanced')!.rows.map((r) => r.id)).toEqual(['workers'])
    expect(find('zzzzz')).toEqual([])
  })

  test('a blank query finds nothing (the page shows the current tab then)', () => {
    expect(find('')).toEqual([])
    expect(find('   ')).toEqual([])
  })
})

describe('advancedSections', () => {
  const rust = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-game', 'src', 'settings.rs'), 'utf8')
  const list = rust.slice(rust.indexOf('pub const SETTINGS'))
  const def = (key: string, more: Partial<Definition> = {}): Definition => ({
    key,
    label: key,
    description: '',
    choices: [],
    defaultDetail: null,
    advanced: false,
    launchOnly: key === 'resolution',
    ...more,
  })
  const definitions = [...list.matchAll(/^ {8}key: "([a-z0-9_]+)",/gm)].map((m) => def(m[1]!))
  const keysOf = (sections: readonly { rows: LayoutRow[] }[]) =>
    sections.flatMap(({ rows }) => rows.flatMap(({ source }) => (source.kind === 'setting' ? [source.key] : [])))

  test('every setting of the game is on one page, once: the headings lose none', () => {
    const others = TABS.filter((tab) => tab !== 'advanced').flatMap((tab) => keysOf(SETTINGS_LAYOUT[tab]))
    const shown = [...others, ...keysOf(advancedSections(definitions))]
    // Resolution is a launch option's row; DLSS 5's and the picture preset have theirs elsewhere (NOT_LISTED).
    const all = definitions.map((d) => d.key).filter((key) => key !== 'resolution' && !NOT_LISTED.has(key))
    expect(all.length).toBeGreaterThan(50)
    expect([...shown].sort()).toEqual([...all].sort())
  })

  test('none is without a heading today; one a newer game has comes last, and an empty heading is not shown', () => {
    expect(advancedSections(definitions).map((s) => s.id)).toEqual(SETTINGS_LAYOUT.advanced.map((s) => s.id))
    const later = advancedSections([...definitions, def('brand_new_key')])
    expect(later.at(-1)).toMatchObject({ id: 'other', rows: [{ id: 'brand_new_key' }] })
    const without = advancedSections(definitions.filter((d) => d.key !== 'frame_pacer'))
    expect(without.map((s) => s.id)).not.toContain('smooth')
  })

  test('the untested ones keep to their fold', () => {
    const sections = advancedSections([def('water_quality', { advanced: true })])
    expect(keysOf(sections)).toEqual(['scaling_mode', 'taa'])
  })
})

describe('untestedGroups', () => {
  const rust = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-game', 'src', 'settings.rs'), 'utf8')
  // The first argument, spelled out or a constant of that file.
  const named = new Map([...rust.matchAll(/^pub const (\w+): &str = "([a-z0-9_]+)";/gm)].map((m) => [m[1]!, m[2]!]))
  const untestedKeys = [...rust.matchAll(/^\s*untested\((?:"([a-z0-9_]+)"|([A-Z_]+)),/gm)].map(
    (m) => m[1] ?? named.get(m[2]!)!,
  )
  const def = (key: string, advanced = true): Definition => ({
    key,
    label: key,
    description: '',
    choices: [],
    defaultDetail: null,
    advanced,
    launchOnly: false,
  })

  test('reads the 81 untested keys of settings.rs', () => {
    expect(untestedKeys).toHaveLength(81)
  })

  test('puts every untested key in exactly one group, in the five groups of the mockup, none left over', () => {
    const groups = untestedGroups(untestedKeys.map((key) => def(key)))
    const placed = groups.flatMap((g) => g.keys)
    expect([...placed].sort()).toEqual([...untestedKeys].sort())
    expect(new Set(placed).size).toBe(placed.length)
    expect(groups.map((g) => [g.id, g.keys.length])).toEqual([
      ['world', 23],
      ['shadows', 15],
      ['lighting', 9],
      ['water', 11],
      ['detail', 23],
    ])
    expect(groups.map((g) => g.title)).toEqual([
      'settings.untested.group.world',
      'settings.untested.group.shadows',
      'settings.untested.group.lighting',
      'settings.untested.group.water',
      'settings.untested.group.detail',
    ])
  })

  test('a key no prefix knows goes to "other", which comes last; empty groups are left out', () => {
    const groups = untestedGroups([def('sample_cache'), def('water_quality'), def('brand_new_thing')])
    expect(groups.map((g) => g.id)).toEqual(['water', 'other'])
    expect(groups[1]).toEqual({
      id: 'other',
      title: 'settings.untested.group.other',
      keys: ['sample_cache', 'brand_new_thing'],
    })
  })

  test('keeps the order of the definitions inside a group', () => {
    const groups = untestedGroups([def('water_tessellation_quality'), def('mirror_quality'), def('water_quality')])
    expect(groups[0]!.keys).toEqual(['water_tessellation_quality', 'mirror_quality', 'water_quality'])
  })

  test('untestedDefinitions keeps the definitions the backend marks advanced, none of the others', () => {
    const all = [def('a_quality', true), def('upscaler', false), def('b_quality', true)]
    expect(untestedDefinitions(all).map((d) => d.key)).toEqual(['a_quality', 'b_quality'])
  })
})

describe('definitionRow', () => {
  const def = (key: string, choices: string[], defaultDetail: string | null = null): Definition => ({
    key,
    label: key,
    description: '',
    choices,
    defaultDetail,
    advanced: true,
    launchOnly: false,
  })

  test('is a setting row with the ids of its key, and the control its choices ask for', () => {
    expect(definitionRow(def('water_quality', ['low', 'medium', 'high', 'ultra']))).toEqual({
      id: 'water_quality',
      source: { kind: 'setting', key: 'water_quality' },
      control: 'stepper',
      label: 'setting.water_quality.label',
      hint: 'setting.water_quality.hint',
    })
    // On and Off with the title's own default, not known here: "Auto" is a third answer. Known, a switch tells the truth.
    expect(definitionRow(def('map_msaa', ['off', 'on'])).control).toBe('segmented')
    expect(definitionRow(def('first_person', ['off', 'on'], 'off')).control).toBe('switch')
    // Steps only for choices that go one way.
    const control = (...choices: string[]) => definitionRow(def('x', choices)).control
    expect(control('centered', 'screen edges')).toBe('select')
    expect(control('off', 'low', 'high')).toBe('stepper')
    expect(control('off', '0.5', '1', '1.5')).toBe('stepper')
    expect(control('-2.0', '-0.5', '0.0', '+1.0')).toBe('stepper')
    expect(control('low', 'ultra', 'medium')).toBe('select')
    expect(control('1', '3', '2')).toBe('select')
    expect(control('low', 'high')).toBe('select')
    expect(control('1x', '2x', 'auto')).toBe('select')
    expect(control(...Array.from({ length: 14 }, (_, i) => String(i)))).toBe('select')
  })

  test('searchRows takes extra rows for a tab, after the layout rows of that tab', () => {
    const extra = definitionRow(def('shadow_soft_shadows', ['low', 'high']))
    const hits = searchRows(
      'soft shadows',
      (row) => (row.id === 'shadow_soft_shadows' ? 'Soft shadows' : ''),
      () => '',
      { advanced: [extra] },
    )
    expect(hits).toEqual([{ tab: 'advanced', rows: [extra] }])
  })
})

describe('the choices and sliders of a setting row', () => {
  test('a default that is none of the choices reads Auto, and each choice can be made', () => {
    const textures: Definition = {
      key: 'texture_sharpness',
      label: '',
      description: '',
      choices: ['off', 'soft', 'full'],
      defaultDetail: 'auto',
      advanced: false,
      launchOnly: false,
    }
    const choices = settingChoices('texture_sharpness', [textures])
    expect(choices.map((c) => c.value)).toEqual(['default', 'off', 'soft', 'full'])
    expect(choices[0]!.label).toBe(t('settings.option.auto'))
  })
  const definitions: Definition[] = [
    {
      key: 'upscaler_mode',
      label: '',
      description: '',
      choices: ['native', 'quality'],
      defaultDetail: null,
      advanced: false,
      launchOnly: false,
    },
    {
      key: 'motion_blur_scale',
      label: '',
      description: 'Strength of the motion blur, a factor on its length (the title’s default is 1).',
      choices: ['0.25', '0.5', '0.75', '1', '1.5', '2'],
      defaultDetail: null,
      advanced: false,
      launchOnly: false,
    },
    {
      key: 'upscaler_sharpening',
      label: '',
      description: '',
      choices: ['off', '0.1', '0.2', '0.3'],
      defaultDetail: 'off',
      advanced: false,
      launchOnly: false,
    },
    {
      key: 'gamma',
      label: '',
      description: 'The picture’s gamma, 2.4 at the title’s default of 15 (gamma x 0.0533 + 1.6).',
      choices: Array.from({ length: 31 }, (_, i) => String(i)),
      defaultDetail: null,
      advanced: false,
      launchOnly: false,
    },
  ]

  test('settingChoices: Auto first, then the definition, translated; a value the file has that the definition lacks is kept', () => {
    expect(settingChoices('upscaler_mode', definitions)).toEqual([
      { value: 'default', label: 'Default (Performance)' },
      { value: 'native', label: 'Native' },
      { value: 'quality', label: 'Quality' },
    ])
    expect(settingChoices('upscaler_mode', definitions, 'odd').at(-1)).toEqual({ value: 'odd', label: 'odd' })
    expect(settingChoices('frame_rate', [])).toEqual([{ value: 'default', label: 'Auto' }])
    i18n.setLang('fr')
    expect(settingChoices('upscaler_mode', definitions)[1]).toEqual({ value: 'native', label: 'Natif' })
  })

  test('sliderText: gamma is the title’s formula, sharpening off reads Off, the rest as the mockup', () => {
    for (const [value, text] of [
      [0, '1.60'],
      [12, '2.24'],
      [15, '2.40'],
      [30, '3.20'],
    ] as const) {
      expect(sliderText(row('gamma'), value)).toBe(text)
      expect(sliderText(row('gamma'), value)).toBe((value * 0.0533 + 1.6).toFixed(2))
    }
    expect(sliderText(row('motion_blur_scale'), 1)).toBe('1.00×')
    expect(sliderText(row('upscaler_sharpening'), 0)).toBe('Off')
    expect(sliderText(row('upscaler_sharpening'), 0.2)).toBe('0.2')
    expect(sliderText(row('upscaler_sharpening'), 0.05)).toBe('0.05')
    expect(sliderText(row('motion_blur_limit'), 16)).toBe('16')
    i18n.setLang('fr')
    expect(sliderText(row('upscaler_sharpening'), 0)).toBe('Non')
  })

  test('settingSliderValue: the file text; an absent key sits at the definition’s own default', () => {
    const [, scale, sharp, gamma] = definitions
    expect(settingSliderValue(row('motion_blur_scale'), '1.5', scale)).toBe(1.5)
    expect(settingSliderValue(row('motion_blur_scale'), 'default', scale)).toBe(1)
    // the layer's default is off, not the mockup's 0.2
    expect(settingSliderValue(row('upscaler_sharpening'), 'default', sharp)).toBe(0)
    expect(settingSliderValue(row('upscaler_sharpening'), 'off', sharp)).toBe(0)
    // the title's default is 15, and a file holding 0 stays 0
    expect(settingSliderValue(row('gamma'), 'default', gamma)).toBe(15)
    expect(settingSliderValue(row('gamma'), '0', gamma)).toBe(0)
    // no definition and no default to read: the left end of the slider
    expect(settingSliderValue(row('gamma'), 'default', undefined)).toBe(0)
  })

  test('settingSliderText writes the step that was chosen: the nearest value of the definition, the lower on a tie, never default', () => {
    const [, scale, sharp, gamma] = definitions
    expect(settingSliderText(1.25, scale)).toBe('1')
    expect(settingSliderText(1.75, scale)).toBe('1.5')
    expect(settingSliderText(1.6, scale)).toBe('1.5')
    expect(settingSliderText(1, scale)).toBe('1')
    expect(settingSliderText(0, sharp)).toBe('off')
    expect(settingSliderText(0.2, sharp)).toBe('0.2')
    expect(settingSliderText(0.3, sharp)).toBe('0.3')
    expect(settingSliderText(0, gamma)).toBe('0')
    expect(settingSliderText(15, gamma)).toBe('15')
    expect(settingSliderText(12, undefined)).toBe('12')
  })
})

describe('slider defaults read from the Rust wording', () => {
  const rust = readFileSync(join(process.cwd(), '..', 'crates', 'leonida-game', 'src', 'settings.rs'), 'utf8')

  /** The `about` text and the target of a settings.rs entry. */
  function rustSetting(key: string): { about: string; field: boolean } {
    const found = new RegExp(
      `key: "${key}",[\\s\\S]*?about: "((?:[^"\\\\]|\\\\.)*)",[\\s\\S]*?target: ([A-Za-z_:]+)`,
    ).exec(rust)
    if (!found) throw new Error(`settings.rs has no entry ${key}`)
    // A title field (`field(...)`) has no layer default: its default is read from the text.
    return { about: found[1]!, field: found[2] === 'field' }
  }

  const sliders = rows.filter((r) => r.control === 'slider' && r.source.kind === 'setting')

  test('every slider over a title field says its default as "default of N" or "default is N"', () => {
    expect(sliders.map((r) => r.id)).toEqual(['gamma'])
    for (const slider of sliders) {
      const key = slider.source.kind === 'setting' ? slider.source.key : ''
      const { about, field } = rustSetting(key)
      if (!field) continue
      expect(about, key).toMatch(/default (?:of|is) -?\d+(?:\.\d+)?/)
    }
  })

  test.each([
    ['gamma', 15],
    ['motion_blur_limit', 16],
    ['motion_blur_scale', 1],
  ])('%s shows the title default %d read from the Rust text, not the range start', (key, expected) => {
    const definition = def(key, { description: rustSetting(key).about })
    expect(settingSliderValue(row(key), 'default', definition)).toBe(expected)
  })
})
