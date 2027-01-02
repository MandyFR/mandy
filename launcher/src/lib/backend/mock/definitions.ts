// The settings the preview shows: the game's own names, choices and defaults (crates/leonida-game/src/settings.rs),
// those the SETTINGS rows place and a few of the others.
import type { Definition } from '../types'

interface More {
  /** What the layer does while the setting is not in the file. */
  by?: string
  /** On the game's "untested" page. */
  untested?: boolean
  description?: string
  /** The native engine has nothing for it. */
  notNative?: boolean
  /** What the native engine's own menu offers, where that is more. */
  native?: string[]
}

function def(key: string, choices: string[], { by, untested, description, notNative, native }: More = {}): Definition {
  return {
    key,
    label: key,
    description: description ?? '',
    choices,
    defaultDetail: by ?? null,
    advanced: untested === true,
    launchOnly: key === 'resolution' || key === 'language',
    native: notNative ? null : (native ?? choices.filter((choice) => !NOT_NATIVE.has(choice))),
  }
}

const SWITCH = ['off', 'on']
/** Choices the native engine does not have. */
const NOT_NATIVE: ReadonlySet<string> = new Set(['dittosr', 'mvfg', 'ditto'])
const QUALITY = ['low', 'medium', 'high', 'ultra']
const CARDS_OWN = 'DLSS where the card has it, else FSR'

export const definitions: Definition[] = [
  def('resolution', [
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
  ]),
  def('hdr', SWITCH, { by: 'off' }),
  def('frame_rate', ['20', '30', '40', '60', 'unlimited'], {
    native: ['20', '30', '40', '60', '116', '120', '138', '144', '158', '165', '224', '240', 'unlimited'],
  }),
  def('frame_pacer', SWITCH, { by: 'on', notNative: true }),
  def('upscaler', ['off', 'dlss', 'fsr', 'dittosr', 'xess'], { by: CARDS_OWN }),
  def('upscaler_mode', ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'], {
    by: 'quality',
  }),
  def('upscaler_sharpening', ['off', '0.05', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1'], {
    by: 'off',
  }),
  def('dlss_rr', SWITCH, { by: 'off' }),
  def('fsr_rr', SWITCH, { by: 'off' }),
  def('frame_warp', SWITCH, { by: 'off' }),
  def('neural_rendering', SWITCH, { by: 'off' }),
  def('exposure', ['-2.0', '-1.0', '-0.5', '0.0', '+0.5', '+1.0', '+2.0'], { by: '0.0 EV' }),
  def('color_cine', ['off', '0.25', '0.5', '0.75', '1'], { by: 'off' }),
  def('no_vignette', SWITCH, { by: 'off' }),
  def('no_letterbox', SWITCH, { by: 'off' }),
  def('texture_sharpness', ['off', 'soft', 'full'], { by: 'soft', notNative: true }),
  def('anisotropic_16', SWITCH, { by: 'on' }),
  def('frame_generation', ['off', '2x', '3x', '4x', '5x', '6x'], { by: 'off' }),
  def('frame_generator', ['dlss', 'fsr', 'mvfg', 'ditto', 'xefg'], { by: CARDS_OWN }),
  def('reflex', ['off', 'on', 'boost'], { by: 'on' }),
  def('texture_detail', ['full', '1 level down', '2 levels down'], { by: 'full' }),
  def('picture_preset', ['ps5-pro'], { by: 'off' }),
  def('first_person', SWITCH, { by: 'off' }),
  def('first_person_fov', ['70', '75', '80', '85', '90', '95', '100', '105', '110', '115', '120']),
  def('trainer', SWITCH, { by: 'off' }),
  def('ultimate_edition', SWITCH, { by: 'off' }),
  def('scaling_mode', ['1/1', '1/2', '2/3', '3/4']),
  def('taa', ['0', '1', '2']),
  def('motion_blur', SWITCH),
  def('full_reflections', SWITCH),
  def('motion_blur_limit', ['4', '8', '12', '16', '24', '32'], { description: 'The title’s default is 16.' }),
  def('motion_blur_scale', ['0.25', '0.5', '0.75', '1', '1.5', '2'], { description: 'The title’s default is 1.' }),
  def(
    'gamma',
    Array.from({ length: 31 }, (_, i) => String(i)),
    { description: 'The title’s default of 15.' },
  ),
  def('sync_interval', ['1', '2', '3', '4']),
  def('shadow_soft_shadows', QUALITY, { untested: true }),
  def('water_quality', QUALITY, { untested: true }),
  def('reflection_quality', QUALITY, { untested: true }),
  def('rt_dynamic_shadows', SWITCH, { untested: true }),
]
