import type { Definition, LaunchOptions, Paths } from '../backend/types'
import type { MessageId } from '../i18n/index.svelte'

/**
 * The tabs of the mockup's SETTINGS page, in nav order. The mockup's Keybinds tab is gone: the keys are set in the game's
 * own menu (F1), which keeps them in controls.ini.
 */
export type SettingsTabId = 'graphics' | 'upscaling' | 'paths' | 'advanced'

/** Where a row's value lives. */
export type FieldSource =
  | { kind: 'launch'; key: keyof LaunchOptions }
  | { kind: 'path'; key: keyof Paths }
  /** A settings.rs definition key (settings.ini). */
  | { kind: 'setting'; key: string }
  | { kind: 'app'; key: 'language' | 'theme' | 'uiSize' }
  /** A button that does something (no value): the NVIDIA driver profile, the shader cache. */
  | { kind: 'action'; key: 'nvProfile' | 'clearCache' | 'shortcuts' }

/** The sources of the rows that are not a settings.rs key. */
type OwnSource = Exclude<FieldSource, { kind: 'setting' }>

/** A row is dimmed when the row `id` of the same tab holds `is` (a list: any of them). Booleans are switch values. */
export interface DimCondition {
  id: string
  is: string | boolean | readonly string[]
}

/** One choice of a row that has its own list (launch and app rows); a missing label shows the value. */
export interface LayoutOption {
  value: string
  label?: MessageId
}

export interface LayoutRow {
  /** The mockup's id, unique inside the tab. */
  id: string
  source: FieldSource
  control: 'segmented' | 'select' | 'switch' | 'slider' | 'number' | 'path' | 'text' | 'themes' | 'button'
  label: MessageId
  hint?: MessageId
  /** Dimmed when any of the conditions holds. */
  dimWhen?: DimCondition | readonly DimCondition[]
  /** The text shown instead of the hint while the row is dimmed. */
  off?: MessageId
  /** Slider bounds. */
  range?: { min: number; max: number; step: number }
  /** The choices of a launch or app row; a `setting` row takes them from its definition. */
  options?: LayoutOption[]
}

export interface LayoutSection {
  id: string
  title: MessageId
  rows: LayoutRow[]
}

interface RowExtras {
  dimWhen?: DimCondition | readonly DimCondition[]
  range?: LayoutRow['range']
  options?: LayoutOption[]
}

/** A row of a settings.rs key: its texts are `setting.<key>.*` (an empty hint text when the mockup shows none). */
function row(
  id: string,
  source: Extract<FieldSource, { kind: 'setting' }>,
  control: LayoutRow['control'],
  extras: Omit<RowExtras, 'options'> = {},
): LayoutRow {
  const stem = `setting.${source.key}`
  const result: LayoutRow = {
    id,
    source,
    control,
    label: `${stem}.label` as MessageId,
    hint: `${stem}.hint` as MessageId,
  }
  if (extras.dimWhen) {
    result.dimWhen = extras.dimWhen
    result.off = `${stem}.off` as MessageId
  }
  if (extras.range) result.range = extras.range
  return result
}

/** A row of any other source: its texts are spelled out, so the id of each is checked against en.json. */
function own(
  id: string,
  source: OwnSource,
  control: LayoutRow['control'],
  texts: { label: MessageId; hint?: MessageId; off?: MessageId },
  extras: RowExtras = {},
): LayoutRow {
  const result: LayoutRow = { id, source, control, label: texts.label }
  if (texts.hint) result.hint = texts.hint
  if (extras.dimWhen) {
    result.dimWhen = extras.dimWhen
    if (texts.off) result.off = texts.off
  }
  if (extras.range) result.range = extras.range
  if (extras.options) result.options = extras.options
  return result
}

function section(id: string, title: MessageId, rows: LayoutRow[]): LayoutSection {
  return { id, title, rows }
}

const opt = (value: string, label?: MessageId): LayoutOption => (label ? { value, label } : { value })

const launch = (key: keyof LaunchOptions): OwnSource => ({ kind: 'launch', key })
const path = (key: keyof Paths): OwnSource => ({ kind: 'path', key })
const setting = (key: string): Extract<FieldSource, { kind: 'setting' }> => ({ kind: 'setting', key })
const app = (key: 'language' | 'theme' | 'uiSize'): OwnSource => ({ kind: 'app', key })
const action = (key: 'nvProfile' | 'clearCache' | 'shortcuts'): OwnSource => ({ kind: 'action', key })

/** Frame generation reads Off for `default` (the setting's default) and for an explicit `off`. */
const FRAME_GENERATION_OFF: DimCondition = { id: 'frame_generation', is: ['default', 'off'] }
const UPSCALER_OFF: DimCondition = { id: 'upscaler', is: 'off' }
const NOT_DLSS: DimCondition = { id: 'upscaler', is: ['off', 'fsr'] }
const MOTION_BLUR_OFF: DimCondition = { id: 'motion_blur', is: 'off' }

/**
 * The mockup's SETTINGS tabs, sections and rows (INVENTORY 3.3). The two buttons of "Driver and cache" are rows of the
 * `action` kind: they hold no value, so nothing counts them as changed.
 */
export const SETTINGS_LAYOUT: Record<SettingsTabId, LayoutSection[]> = {
  graphics: [
    section('display', 'settings.graphics.section.display', [
      own(
        'console',
        launch('console'),
        'segmented',
        { label: 'settings.graphics.console.label', hint: 'settings.graphics.console.hint' },
        {
          options: [
            opt('series-s', 'settings.graphics.console.option.series_s'),
            opt('series-x', 'settings.graphics.console.option.series_x'),
            // Not a console of its own: the Series X with the game's picture preset on (`graphicsPreset`).
            opt('ps5-pro', 'settings.graphics.console.option.ps5_pro'),
          ],
        },
      ),
      // Game default passes nothing, so the choice made in the game (F1, Alt+Enter) is kept; the other two win over it.
      own(
        'displayMode',
        launch('displayMode'),
        'segmented',
        { label: 'settings.graphics.displayMode.label', hint: 'settings.graphics.displayMode.hint' },
        {
          options: [
            opt('default', 'settings.graphics.displayMode.option.default'),
            opt('borderless', 'settings.graphics.displayMode.option.borderless'),
            opt('windowed', 'settings.graphics.displayMode.option.windowed'),
          ],
        },
      ),
      own(
        'hdr',
        launch('hdr'),
        'segmented',
        { label: 'settings.graphics.hdr.label', hint: 'settings.graphics.hdr.hint' },
        {
          options: [
            opt('default', 'settings.graphics.hdr.option.default'),
            opt('on', 'settings.graphics.hdr.option.on'),
            opt('off', 'settings.graphics.hdr.option.off'),
          ],
        },
      ),
      own(
        'resolution',
        launch('resolution'),
        'select',
        { label: 'settings.graphics.resolution.label' },
        {
          options: [
            opt('default', 'settings.graphics.resolution.option.default'),
            opt('3840x2160', 'settings.graphics.resolution.option.3840x2160'),
            opt('5120x1440', 'settings.graphics.resolution.option.5120x1440'),
            opt('3440x1440', 'settings.graphics.resolution.option.3440x1440'),
            opt('2560x1440', 'settings.graphics.resolution.option.2560x1440'),
            opt('1920x1080', 'settings.graphics.resolution.option.1920x1080'),
            opt('1664x936', 'settings.graphics.resolution.option.1664x936'),
            opt('1280x720', 'settings.graphics.resolution.option.1280x720'),
          ],
        },
      ),
      own('ultrawide', launch('ultrawide'), 'switch', { label: 'settings.graphics.ultrawide.label' }),
      row('frame_rate', setting('frame_rate'), 'segmented'),
    ]),
    section('image', 'settings.graphics.section.image', [
      row('texture_detail', setting('texture_detail'), 'segmented'),
      row('gamma', setting('gamma'), 'slider', { range: { min: 0, max: 30, step: 1 } }),
    ]),
    section('post_processing', 'settings.graphics.section.post_processing', [
      row('motion_blur', setting('motion_blur'), 'segmented'),
      row('motion_blur_limit', setting('motion_blur_limit'), 'slider', {
        dimWhen: MOTION_BLUR_OFF,
        range: { min: 4, max: 32, step: 1 },
      }),
      row('motion_blur_scale', setting('motion_blur_scale'), 'slider', {
        dimWhen: MOTION_BLUR_OFF,
        range: { min: 0.25, max: 2, step: 0.25 },
      }),
    ]),
  ],
  upscaling: [
    section('upscaling', 'settings.upscaling.section.upscaling', [
      row('upscaler', setting('upscaler'), 'segmented'),
      row('upscaler_mode', setting('upscaler_mode'), 'select', { dimWhen: UPSCALER_OFF }),
      row('upscaler_sharpening', setting('upscaler_sharpening'), 'slider', {
        dimWhen: UPSCALER_OFF,
        range: { min: 0, max: 1, step: 0.1 },
      }),
      own(
        'dlssPreset',
        launch('dlssPreset'),
        'select',
        { label: 'settings.upscaling.dlssPreset.label', off: 'settings.upscaling.dlssPreset.off' },
        {
          dimWhen: NOT_DLSS,
          options: [
            opt('default', 'settings.upscaling.dlssPreset.option.default'),
            ...['M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A'].map((letter) => opt(letter)),
          ],
        },
      ),
      own(
        'dlssInt8',
        launch('dlssInt8'),
        'select',
        {
          label: 'settings.upscaling.dlssInt8.label',
          hint: 'settings.upscaling.dlssInt8.hint',
          off: 'settings.upscaling.dlssInt8.off',
        },
        {
          dimWhen: NOT_DLSS,
          options: [
            opt('off', 'settings.upscaling.dlssInt8.option.off'),
            opt('auto-precision', 'settings.upscaling.dlssInt8.option.auto_precision'),
            opt('auto-performance', 'settings.upscaling.dlssInt8.option.auto_performance'),
            opt('m-int8', 'settings.upscaling.dlssInt8.option.m_int8'),
            opt('m-perf', 'settings.upscaling.dlssInt8.option.m_perf'),
            opt('l-int8', 'settings.upscaling.dlssInt8.option.l_int8'),
            opt('l-perf', 'settings.upscaling.dlssInt8.option.l_perf'),
          ],
        },
      ),
    ]),
    section('frame_generation', 'settings.upscaling.section.frame_generation', [
      row('frame_generation', setting('frame_generation'), 'segmented'),
      row('frame_generator', setting('frame_generator'), 'segmented', { dimWhen: FRAME_GENERATION_OFF }),
      own('useMfgUnlocker', launch('useMfgUnlocker'), 'switch', {
        label: 'settings.upscaling.useMfgUnlocker.label',
        hint: 'settings.upscaling.useMfgUnlocker.hint',
      }),
      row('reflex', setting('reflex'), 'segmented'),
    ]),
  ],
  paths: [
    section('language', 'settings.paths.section.language', [
      own(
        'language',
        app('language'),
        'select',
        { label: 'settings.paths.language.label' },
        {
          options: [
            opt('', 'settings.paths.language.option.auto'),
            opt('en', 'settings.paths.language.option.en'),
            opt('fr', 'settings.paths.language.option.fr'),
            opt('es', 'settings.paths.language.option.es'),
            opt('pt', 'settings.paths.language.option.pt'),
            opt('de', 'settings.paths.language.option.de'),
            opt('ru', 'settings.paths.language.option.ru'),
          ],
        },
      ),
      own('skipIntro', launch('skipIntro'), 'switch', { label: 'settings.paths.skipIntro.label' }),
    ]),
    // The trainer menu (F4), off by default: the game's F1 menu shows the same option, changed while the game runs.
    section('in_game', 'settings.paths.section.in_game', [row('trainer', setting('trainer'), 'segmented')]),
    section('appearance', 'settings.paths.section.appearance', [
      own(
        'uiSize',
        app('uiSize'),
        'segmented',
        { label: 'settings.paths.uiSize.label' },
        {
          options: [
            opt('auto', 'settings.paths.uiSize.option.auto'),
            opt('90', 'settings.paths.uiSize.option.90'),
            opt('100', 'settings.paths.uiSize.option.100'),
            opt('115', 'settings.paths.uiSize.option.115'),
            opt('130', 'settings.paths.uiSize.option.130'),
          ],
        },
      ),
      own('theme', app('theme'), 'themes', {
        label: 'settings.paths.theme.label',
        hint: 'settings.paths.theme.hint',
      }),
    ]),
    section('folders', 'settings.paths.section.folders', [
      own('gameDir', path('gameDir'), 'path', { label: 'settings.paths.gameDir.label' }),
      own('coreDir', path('leonidaExe'), 'path', {
        label: 'settings.paths.coreDir.label',
        hint: 'settings.paths.coreDir.hint',
      }),
      own('dataDir', path('dataDir'), 'path', { label: 'settings.paths.dataDir.label' }),
      own('cacheDir', path('cacheDir'), 'path', { label: 'settings.paths.cacheDir.label' }),
      own('shortcuts', action('shortcuts'), 'button', {
        label: 'settings.paths.shortcuts.label',
        hint: 'settings.paths.shortcuts.hint',
      }),
    ]),
    section('driver', 'settings.paths.section.driver', [
      own('nvProfile', action('nvProfile'), 'button', {
        label: 'settings.paths.nvProfile.label',
        hint: 'settings.paths.nvProfile.hint',
      }),
      own('clearCache', action('clearCache'), 'button', {
        label: 'settings.paths.clearCache.label',
        hint: 'settings.paths.clearCache.hint',
      }),
    ]),
  ],
  advanced: [
    section('engine', 'settings.advanced.section.engine', [
      own(
        'rt',
        launch('rt'),
        'segmented',
        { label: 'settings.advanced.rt.label' },
        {
          options: [
            opt('hardware', 'settings.advanced.rt.option.hardware'),
            opt('off', 'settings.advanced.rt.option.off'),
          ],
        },
      ),
      own(
        'workers',
        launch('subrenderWorkers'),
        'select',
        { label: 'settings.advanced.workers.label' },
        { options: Array.from({ length: 16 }, (_, i) => opt(String(i + 1))) },
      ),
      row('taa', setting('taa'), 'segmented'),
      row('sync_interval', setting('sync_interval'), 'segmented'),
      row('renderScale', setting('scaling_mode'), 'select'),
      own('mipBias', launch('mipBias'), 'number', { label: 'settings.advanced.mipBias.label' }),
      own('streamBudget', launch('streamBudget'), 'number', { label: 'settings.advanced.streamBudget.label' }),
      own('vramBudget', launch('cardBudget'), 'number', { label: 'settings.advanced.vramBudget.label' }),
      own('dsCache', launch('dstorageCacheGb'), 'number', { label: 'settings.advanced.dsCache.label' }),
    ]),
    section('editions', 'settings.advanced.section.editions', [
      own('ultimate', launch('ultimateEdition'), 'switch', { label: 'settings.advanced.ultimate.label' }),
      own('vicecity', launch('viceCityPack'), 'switch', { label: 'settings.advanced.vicecity.label' }),
      own('mfgDll', launch('mfgUnlocker'), 'path', { label: 'settings.advanced.mfgDll.label' }),
      own('replDir', path('shaderReplace'), 'path', { label: 'settings.advanced.replDir.label' }),
    ]),
    section('launch_options', 'settings.advanced.section.launch_options', [
      own('raw', launch('advanced'), 'text', {
        label: 'settings.advanced.raw.label',
        hint: 'settings.advanced.raw.hint',
      }),
    ]),
  ],
}

/** Whether a row is dimmed, given the current value of the rows it depends on (`read` takes a row id of the tab). */
export function isDimmed(row: LayoutRow, read: (id: string) => string | boolean): boolean {
  if (row.dimWhen === undefined) return false
  const conditions: readonly DimCondition[] = Array.isArray(row.dimWhen) ? row.dimWhen : [row.dimWhen as DimCondition]
  return conditions.some(({ id, is }) => {
    const value = read(id)
    return Array.isArray(is) ? (is as readonly unknown[]).includes(value) : value === is
  })
}

/**
 * The settings.rs keys no row shows and the tab Advanced leaves out too: DLSS 5's switch (`neural_rendering`) has its own
 * section in Upscaling (DlssNrSection), and its strengths and style keep the game's defaults (changed in F1 only); the
 * picture preset is a choice of the row "Graphics preset" (`graphicsPreset`).
 */
export const NOT_LISTED: ReadonlySet<string> = new Set([
  'neural_rendering',
  'neural_intensity',
  'neural_tone',
  'neural_structure',
  'neural_skin',
  'neural_style',
  'picture_preset',
])

/**
 * The definitions no row names (a `setting` or `launch` row of that key): the tab Advanced shows them after its own rows,
 * so nothing of settings.rs goes missing (DittoSR, MVFG and the layer's generator are choices of the rows that name them),
 * save those of NOT_LISTED.
 */
export function unplacedDefinitions(definitions: Definition[]): Definition[] {
  const placed = new Set<string>(NOT_LISTED)
  for (const sections of Object.values(SETTINGS_LAYOUT)) {
    for (const { rows } of sections) {
      for (const { source } of rows) {
        if (source.kind === 'setting' || source.kind === 'launch') placed.add(source.key)
      }
    }
  }
  return definitions.filter((definition) => !placed.has(definition.key))
}
