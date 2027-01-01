import type { Definition, LaunchOptions, Paths } from '../backend/types'
import type { MessageId } from '../i18n/index.svelte'
import { WORKERS } from './fields'

/** The tabs of the SETTINGS page, in nav order. No keys: they are set in the game's own menu (F1). */
export type SettingsTabId = 'image' | 'display' | 'paths' | 'launcher' | 'advanced'

/** The window's own settings: they apply at once. */
export type AppKey = 'language' | 'theme' | 'uiSize' | 'minimizeWhilePlaying' | 'countPlays'

export type F1Key = 'skip_intro' | 'vsync' | 'ray_tracing'

/** Whether an option of the F1 menu's file is on while no line there says so. */
export const onByItself = (key: F1Key): boolean => key === 'ray_tracing'

/** Where a row's value lives. */
export type FieldSource =
  | { kind: 'launch'; key: keyof LaunchOptions }
  | { kind: 'path'; key: keyof Paths }
  /** A settings.rs definition key (settings.ini). */
  | { kind: 'setting'; key: string }
  /** An option kept in the file of the game's F1 menu alone (settings.rs `MENU_KEYS`): `1` or `0`, and no line where it is as by itself (`onByItself`). */
  | { kind: 'f1'; key: F1Key }
  | { kind: 'app'; key: AppKey }
  /** A button that does something (no value): the NVIDIA driver profile, the shader cache. */
  | { kind: 'action'; key: 'nvProfile' | 'clearCache' | 'clearNative' | 'shortcuts' | 'givenZip' | 'playtime' }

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
  /** Its id, unique inside the tab. */
  id: string
  source: FieldSource
  /** A `stepper` goes one way: its choices are ordered, from the least to the most. */
  control: 'segmented' | 'stepper' | 'select' | 'switch' | 'slider' | 'number' | 'path' | 'text' | 'themes' | 'button'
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
  /** Show a saved number outside the choices as an extra option with this unit. */
  keptOptionUnit?: MessageId
}

export interface LayoutSection {
  id: string
  title: MessageId
  rows: LayoutRow[]
  /** Keys of settings.rs shown after the rows, each as its definition says (`definitionRow`): on Advanced only. */
  keys?: readonly string[]
}

interface RowExtras {
  dimWhen?: DimCondition | readonly DimCondition[]
  /** The text beside the control, when the setting's own ("Mode") says too little on this page. */
  label?: MessageId
  range?: LayoutRow['range']
  options?: LayoutOption[]
  keptOptionUnit?: MessageId
}

/** A row of a settings.rs key: its texts are `setting.<key>.*` (an empty hint text when the mockup shows none). */
function row(
  id: string,
  source: Extract<FieldSource, { kind: 'setting' }>,
  control: LayoutRow['control'],
  extras: Omit<RowExtras, 'options' | 'keptOptionUnit'> = {},
): LayoutRow {
  const stem = `setting.${source.key}`
  const result: LayoutRow = {
    id,
    source,
    control,
    label: extras.label ?? (`${stem}.label` as MessageId),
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
  extras: Omit<RowExtras, 'label'> = {},
): LayoutRow {
  const result: LayoutRow = { id, source, control, label: texts.label }
  if (texts.hint) result.hint = texts.hint
  if (extras.dimWhen) {
    result.dimWhen = extras.dimWhen
    if (texts.off) result.off = texts.off
  }
  if (extras.range) result.range = extras.range
  if (extras.options) result.options = extras.options
  if (extras.keptOptionUnit) result.keptOptionUnit = extras.keptOptionUnit
  return result
}

function section(id: string, title: MessageId, rows: LayoutRow[], keys?: readonly string[]): LayoutSection {
  return keys ? { id, title, rows, keys } : { id, title, rows }
}

const opt = (value: string, label?: MessageId): LayoutOption => (label ? { value, label } : { value })

const launch = (key: keyof LaunchOptions): OwnSource => ({ kind: 'launch', key })
const path = (key: keyof Paths): OwnSource => ({ kind: 'path', key })
const setting = (key: string): Extract<FieldSource, { kind: 'setting' }> => ({ kind: 'setting', key })
const app = (key: AppKey): OwnSource => ({ kind: 'app', key })
const action = (key: Extract<OwnSource, { kind: 'action' }>['key']): OwnSource => ({ kind: 'action', key })

/** Frame generation reads Off for `default` (the setting's default) and for an explicit `off`. */
const FRAME_GENERATION_OFF: DimCondition = { id: 'frame_generation', is: ['default', 'off'] }
const UPSCALER_OFF: DimCondition = { id: 'upscaler', is: 'off' }
const NOT_DLSS: DimCondition = { id: 'upscaler', is: ['off', 'fsr', 'xess'] }
const NOT_FSR: DimCondition = { id: 'upscaler', is: ['off', 'dlss', 'xess'] }
const RECONSTRUCTION_OFF: DimCondition = { id: 'dlss_rr', is: ['default', 'off'] }
const MOTION_BLUR_OFF: DimCondition = { id: 'motion_blur', is: 'off' }

/**
 * The SETTINGS tabs, sections and rows. The two buttons of "Driver and cache" are rows of the `action` kind: they hold no
 * value, so nothing counts them as changed.
 */
export const SETTINGS_LAYOUT: Record<SettingsTabId, LayoutSection[]> = {
  image: [
    section('quality', 'settings.section.quality', [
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
      row('upscaler', setting('upscaler'), 'segmented'),
      row('upscaler_mode', setting('upscaler_mode'), 'stepper', {
        label: 'settings.image.mode',
        dimWhen: UPSCALER_OFF,
      }),
      // Beside what decides the picture's cost, not with the other textures: it is the first thing to lower on 8 GB.
      row('texture_detail', setting('texture_detail'), 'stepper'),
      row('upscaler_sharpening', setting('upscaler_sharpening'), 'stepper', { dimWhen: UPSCALER_OFF }),
      own('rayTracing', { kind: 'f1', key: 'ray_tracing' }, 'switch', {
        label: 'settings.graphics.rayTracing.label',
        hint: 'settings.graphics.rayTracing.hint',
      }),
      row('dlss_rr', setting('dlss_rr'), 'switch', { dimWhen: NOT_DLSS }),
      row('raw_reflections', setting('raw_reflections'), 'switch', { dimWhen: [NOT_DLSS, RECONSTRUCTION_OFF] }),
      row('fsr_rr', setting('fsr_rr'), 'switch', { dimWhen: NOT_FSR }),
      own(
        'dlssPreset',
        launch('dlssPreset'),
        'select',
        {
          label: 'settings.upscaling.dlssPreset.label',
          hint: 'settings.upscaling.dlssPreset.hint',
          off: 'settings.upscaling.dlssPreset.off',
        },
        {
          dimWhen: NOT_DLSS,
          options: [
            opt('default', 'settings.upscaling.dlssPreset.option.default'),
            ...['M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A'].map((letter) => opt(letter)),
          ],
        },
      ),
    ]),
    section('smoothness', 'settings.section.smoothness', [
      row('frame_generation', setting('frame_generation'), 'segmented'),
      row('frame_generator', setting('frame_generator'), 'segmented', { dimWhen: FRAME_GENERATION_OFF }),
      own('useMfgUnlocker', launch('useMfgUnlocker'), 'switch', {
        label: 'settings.upscaling.useMfgUnlocker.label',
        hint: 'settings.upscaling.useMfgUnlocker.hint',
      }),
      row('reflex', setting('reflex'), 'segmented'),
    ]),
    section('textures', 'settings.section.textures', [
      row('texture_sharpness', setting('texture_sharpness'), 'segmented'),
      row('anisotropic_16', setting('anisotropic_16'), 'switch'),
    ]),
    section('post_processing', 'settings.graphics.section.post_processing', [
      row('motion_blur', setting('motion_blur'), 'segmented'),
      row('motion_blur_limit', setting('motion_blur_limit'), 'stepper', { dimWhen: MOTION_BLUR_OFF }),
      row('motion_blur_scale', setting('motion_blur_scale'), 'stepper', { dimWhen: MOTION_BLUR_OFF }),
    ]),
  ],
  display: [
    section('screen', 'settings.section.screen', [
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
        'gameDisplay',
        launch('gameDisplay'),
        'select',
        { label: 'settings.graphics.gameDisplay.label', hint: 'settings.graphics.gameDisplay.hint' },
        {
          options: [
            opt('last', 'settings.graphics.gameDisplay.option.last'),
            opt('primary', 'settings.graphics.gameDisplay.option.primary'),
          ],
        },
      ),
      own(
        'resolution',
        launch('resolution'),
        'select',
        { label: 'settings.graphics.resolution.label', hint: 'settings.graphics.resolution.hint' },
        {
          options: [
            opt('default', 'settings.graphics.resolution.option.default'),
            opt('5120x2160', 'settings.graphics.resolution.option.5120x2160'),
            opt('3840x2400', 'settings.graphics.resolution.option.3840x2400'),
            opt('3840x2160', 'settings.graphics.resolution.option.3840x2160'),
            opt('3456x2160', 'settings.graphics.resolution.option.3456x2160'),
            opt('5120x1440', 'settings.graphics.resolution.option.5120x1440'),
            opt('3840x1600', 'settings.graphics.resolution.option.3840x1600'),
            opt('3024x1890', 'settings.graphics.resolution.option.3024x1890'),
            opt('3440x1440', 'settings.graphics.resolution.option.3440x1440'),
            opt('3840x1080', 'settings.graphics.resolution.option.3840x1080'),
            opt('2560x1600', 'settings.graphics.resolution.option.2560x1600'),
            opt('2560x1440', 'settings.graphics.resolution.option.2560x1440'),
            opt('2304x1440', 'settings.graphics.resolution.option.2304x1440'),
            opt('2560x1080', 'settings.graphics.resolution.option.2560x1080'),
            opt('1920x1200', 'settings.graphics.resolution.option.1920x1200'),
            opt('1920x1080', 'settings.graphics.resolution.option.1920x1080'),
            opt('1728x1080', 'settings.graphics.resolution.option.1728x1080'),
            opt('1680x1050', 'settings.graphics.resolution.option.1680x1050'),
            opt('1664x936', 'settings.graphics.resolution.option.1664x936'),
            opt('1280x800', 'settings.graphics.resolution.option.1280x800'),
            opt('1280x720', 'settings.graphics.resolution.option.1280x720'),
          ],
        },
      ),
      row('frame_rate', setting('frame_rate'), 'segmented'),
      // `frame_rate` counts the game's own frames; this one all that are shown, generated ones too.
      own(
        'totalFrameRate',
        launch('totalFrameRate'),
        'select',
        { label: 'settings.graphics.totalFrameRate.label', hint: 'settings.graphics.totalFrameRate.hint' },
        {
          options: [
            opt('default', 'settings.graphics.totalFrameRate.option.default'),
            opt('auto', 'settings.graphics.totalFrameRate.option.auto'),
            opt('60', 'settings.graphics.totalFrameRate.option.60'),
            opt('90', 'settings.graphics.totalFrameRate.option.90'),
            opt('116', 'settings.graphics.totalFrameRate.option.116'),
            opt('120', 'settings.graphics.totalFrameRate.option.120'),
            opt('138', 'settings.graphics.totalFrameRate.option.138'),
            opt('144', 'settings.graphics.totalFrameRate.option.144'),
            opt('158', 'settings.graphics.totalFrameRate.option.158'),
            opt('165', 'settings.graphics.totalFrameRate.option.165'),
            opt('180', 'settings.graphics.totalFrameRate.option.180'),
            opt('224', 'settings.graphics.totalFrameRate.option.224'),
            opt('240', 'settings.graphics.totalFrameRate.option.240'),
          ],
        },
      ),
      // No tearing. `sync_interval` below is the title's own count of refreshes a frame, shown only without a cap.
      own('vsync', { kind: 'f1', key: 'vsync' }, 'switch', {
        label: 'settings.graphics.vsync.label',
        hint: 'settings.graphics.vsync.hint',
      }),
      row('sync_interval', setting('sync_interval'), 'segmented'),
      row('gamma', setting('gamma'), 'slider', { range: { min: 0, max: 30, step: 1 } }),
    ]),
    section('hdr', 'settings.section.hdr', [
      row('hdr', setting('hdr'), 'switch'),
      row('hdr_brightness', setting('hdr_brightness'), 'select'),
      row('hdr_peak_brightness', setting('hdr_peak_brightness'), 'select'),
      row('hdr_black_level', setting('hdr_black_level'), 'select'),
      row('hdr_paper_white', setting('hdr_paper_white'), 'stepper'),
    ]),
  ],
  paths: [
    // Shown where the native engine's programs are (`EngineStore.offered`).
    section('engine', 'settings.paths.section.engine', [
      own(
        'engine',
        launch('engine'),
        'segmented',
        { label: 'settings.paths.engine.label', hint: 'settings.paths.engine.hint' },
        {
          options: [
            opt('usual', 'settings.paths.engine.option.usual'),
            opt('native', 'settings.paths.engine.option.native'),
          ],
        },
      ),
      own('clearNative', action('clearNative'), 'button', {
        label: 'settings.paths.clearNative.label',
        hint: 'settings.paths.clearNative.hint',
      }),
    ]),
    section('folders', 'settings.paths.section.folders', [
      own('gameDir', path('gameDir'), 'path', {
        label: 'settings.paths.gameDir.label',
        hint: 'settings.paths.gameDir.hint',
      }),
      own('coreDir', path('leonidaExe'), 'path', {
        label: 'settings.paths.coreDir.label',
        hint: 'settings.paths.coreDir.hint',
      }),
      own('dataDir', path('dataDir'), 'path', {
        label: 'settings.paths.dataDir.label',
        hint: 'settings.paths.dataDir.hint',
      }),
      own('cacheDir', path('cacheDir'), 'path', {
        label: 'settings.paths.cacheDir.label',
        hint: 'settings.paths.cacheDir.hint',
      }),
    ]),
    // The trainer menu (F4), off by default: the game's F1 menu shows the same option, changed while the game runs.
    section('in_game', 'settings.paths.section.in_game', [
      own('skipIntro', { kind: 'f1', key: 'skip_intro' }, 'switch', {
        label: 'settings.paths.skipIntro.label',
        hint: 'settings.paths.skipIntro.hint',
      }),
      row('trainer', setting('trainer'), 'switch'),
      // The Ultimate Edition and the Vintage Vice City Pack, for those who own them: nothing offline can tell, so it is theirs to say.
      row('ultimate_edition', setting('ultimate_edition'), 'switch'),
    ]),
    section('driver', 'settings.paths.section.driver', [
      own(
        'dsCache',
        launch('dstorageCacheGb'),
        'segmented',
        { label: 'settings.advanced.dsCache.label', hint: 'settings.advanced.dsCache.hint' },
        {
          keptOptionUnit: 'settings.unit.gb',
          options: [
            opt('', 'settings.advanced.dsCache.option.auto'),
            opt('0', 'settings.advanced.dsCache.option.0'),
            opt('20', 'settings.advanced.dsCache.option.20'),
            opt('40', 'settings.advanced.dsCache.option.40'),
            opt('65', 'settings.advanced.dsCache.option.65'),
            opt('200', 'settings.advanced.dsCache.option.200'),
          ],
        },
      ),
      // Shown where the native engine's programs are (`TexturesStore.offered`); its buttons are under it (`TexturesAhead.svelte`).
      own(
        'texturesAhead',
        launch('texturesAhead'),
        'segmented',
        { label: 'settings.paths.texturesAhead.label', hint: 'settings.paths.texturesAhead.hint' },
        {
          options: [
            opt('no', 'settings.paths.texturesAhead.option.no'),
            opt('large', 'settings.paths.texturesAhead.option.large'),
            opt('all', 'settings.paths.texturesAhead.option.all'),
          ],
        },
      ),
      // Shown where the native engine is (`CardTexturesStore.offered`); its size and its folder are under it (`CardTextures.svelte`).
      own(
        'cardTextures',
        launch('cardTextures'),
        'segmented',
        { label: 'settings.paths.cardTextures.label', hint: 'settings.paths.cardTextures.hint' },
        {
          options: [
            opt('no', 'settings.paths.cardTextures.option.no'),
            opt('8', 'settings.paths.cardTextures.option.8'),
            opt('16', 'settings.paths.cardTextures.option.16'),
            opt('32', 'settings.paths.cardTextures.option.32'),
            opt('all', 'settings.paths.cardTextures.option.all'),
          ],
        },
      ),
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
  launcher: [
    section('appearance', 'settings.paths.section.appearance', [
      own(
        'language',
        app('language'),
        'select',
        { label: 'settings.paths.language.label', hint: 'settings.paths.language.hint' },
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
      own(
        'uiSize',
        app('uiSize'),
        'segmented',
        { label: 'settings.paths.uiSize.label', hint: 'settings.paths.uiSize.hint' },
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
    section('behaviour', 'settings.section.behaviour', [
      own('minimizeWhilePlaying', app('minimizeWhilePlaying'), 'switch', {
        label: 'settings.paths.minimizeWhilePlaying.label',
        hint: 'settings.paths.minimizeWhilePlaying.hint',
      }),
      own('shortcuts', action('shortcuts'), 'button', {
        label: 'settings.paths.shortcuts.label',
        hint: 'settings.paths.shortcuts.hint',
      }),
      own('playtime', action('playtime'), 'button', {
        label: 'settings.launcher.playtime.label',
        hint: 'settings.launcher.playtime.hint',
      }),
      // Shown only by a launcher that has a relay to tell (`Bootstrap.liveCount`).
      own('countPlays', app('countPlays'), 'switch', {
        label: 'settings.launcher.countPlays.label',
        hint: 'settings.launcher.countPlays.hint',
      }),
    ]),
    section('updates', 'settings.section.updates', [
      own('givenZip', action('givenZip'), 'button', {
        label: 'settings.launcher.givenZip.label',
        hint: 'settings.launcher.givenZip.hint',
      }),
    ]),
  ],
  advanced: [
    section('engine', 'settings.advanced.section.engine', [
      own(
        'workers',
        launch('subrenderWorkers'),
        'segmented',
        { label: 'settings.advanced.workers.label', hint: 'settings.advanced.workers.hint' },
        { options: WORKERS.map((count) => opt(count)) },
      ),
    ]),
    // The headings of the game's F1 menu, in its words, for what has no page of its own here: a player who knows a setting
    // from there finds it under the same one. One a newer game has and no heading names comes last (`advancedSections`).
    section(
      'memory',
      'settings.advanced.section.memory',
      [
        own('streamBudget', launch('streamBudget'), 'number', {
          label: 'settings.advanced.streamBudget.label',
          hint: 'settings.advanced.streamBudget.hint',
        }),
        own('vramBudget', launch('cardBudget'), 'number', {
          label: 'settings.advanced.vramBudget.label',
          hint: 'settings.advanced.vramBudget.hint',
        }),
      ],
      ['nvapi_cvv'],
    ),
    section('smooth', 'settings.advanced.section.smooth', [], ['frame_pacer']),
    section('fine_tuning', 'settings.advanced.section.fine_tuning', [
      row('renderScale', setting('scaling_mode'), 'select'),
      row('taa', setting('taa'), 'segmented'),
    ]),
    section('warp', 'settings.advanced.section.warp', [], ['frame_warp', 'frame_warp_reach']),
    section('detail', 'settings.advanced.section.detail', [], ['sharp_at_speed']),
    section('light', 'settings.advanced.section.light', [], ['full_reflections', 'reflection_sparkles']),
    section(
      'effects',
      'settings.advanced.section.effects',
      [],
      ['depth_of_field', 'heat_haze', 'no_vignette', 'effect_vignettes', 'no_letterbox'],
    ),
    section('streets', 'settings.advanced.section.streets', [], ['crowd_density', 'traffic_density']),
    section(
      'colors',
      'settings.advanced.section.colors',
      [],
      ['exposure', 'color_contrast', 'color_saturation', 'color_warmth'],
    ),
    section(
      'finish',
      'settings.advanced.section.finish',
      [],
      ['color_clarity', 'color_sharpness', 'color_grain', 'color_vignette'],
    ),
    section(
      'film',
      'settings.advanced.section.film',
      [],
      [
        'color_cine',
        'color_two_strip',
        'color_tint_strength',
        'color_tint',
        'color_split',
        'color_shadow_tint',
        'color_light_tint',
        'color_neutral_greys',
      ],
    ),
    section('wide', 'settings.advanced.section.wide', [], ['hud_placement', 'hud_scale']),
    section('menu', 'settings.advanced.section.menu', [], ['language', 'perf_alerts', 'memory_warning']),
    section('sound', 'settings.advanced.section.sound', [], ['quiet_behind']),
    section('camera', 'settings.advanced.section.camera', [], ['first_person', 'first_person_fov']),
    section('overrides', 'settings.advanced.section.overrides', [
      own('mfgDll', launch('mfgUnlocker'), 'path', {
        label: 'settings.advanced.mfgDll.label',
        hint: 'settings.advanced.mfgDll.hint',
      }),
      own('replDir', path('shaderReplace'), 'path', {
        label: 'settings.advanced.replDir.label',
        hint: 'settings.advanced.replDir.hint',
      }),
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
 * section in Image (DlssNrSection), and its strengths, style, level, size and mask keep the game's defaults (changed in F1
 * only); the picture preset is a choice of the row "Graphics preset" (`graphicsPreset`).
 */
export const NOT_LISTED: ReadonlySet<string> = new Set([
  'neural_rendering',
  'neural_intensity',
  'neural_tone',
  'neural_structure',
  'neural_skin',
  'neural_style',
  'neural_level',
  'neural_scale',
  'neural_local_tone',
  'neural_auto_mask',
  'neural_keep_lights',
  'neural_force',
  'picture_preset',
])

/**
 * The definitions no row names (a `setting` or `launch` row of that key): the tab Advanced shows them (`advancedSections`),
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
