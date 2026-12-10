import { t } from './i18n'
import type { Definition, LaunchOptions, Paths, SettingsTab } from './types'

export interface PathFieldMeta {
  key: keyof Paths
  label: string
  shortLabel: string
  optional?: boolean
  advanced?: boolean
  ext?: string
  help: string
}

export const pathFields: PathFieldMeta[] = [
  {
    key: 'gameDir',
    label: t('Game Folder'),
    shortLabel: t('Game'),
    help: t('Folder containing game_scarlett_master.exe'),
  },
  {
    key: 'leonidaExe',
    label: t('Mandy Core (leonida.exe)'),
    shortLabel: 'leonida.exe',
    ext: 'exe',
    help: t('Path to leonida.exe'),
  },
  {
    key: 'dataDir',
    label: t('Data Directory'),
    shortLabel: t('Data'),
    help: t('Saves and settings.ini'),
  },
  {
    key: 'cacheDir',
    label: t('Shader Cache Directory'),
    shortLabel: t('Cache'),
    help: t('Compiled shaders and pipeline cache'),
  },
  {
    key: 'bindings',
    label: t('Mouse & Keyboard Bindings'),
    shortLabel: t('Bindings'),
    optional: true,
    ext: 'ini',
    help: t('Optional custom bindings.ini file'),
  },
  {
    key: 'shaderReplace',
    label: t('Shader Replacements Folder'),
    shortLabel: t('Shaders'),
    optional: true,
    advanced: true,
    help: t('Leave blank to use bundled shader-replace/'),
  },
]

export type LaunchControlType = 'segmented' | 'select' | 'toggle' | 'integer' | 'decimal' | 'dll'

export interface LaunchFieldMeta {
  key: keyof LaunchOptions
  label: string
  description: string
  control: LaunchControlType
  choices?: [string, string][]
  placeholder?: string
  unit?: string
  min?: number
  max?: number
}

const pairChoices = (...values: string[]): [string, string][] => values.map(v => [v, v])

export const launchFields: LaunchFieldMeta[] = [
  {
    key: 'console',
    label: t('Console Profile'),
    description: t('Series S uses less VRAM and hits 60 FPS more easily; Series X uses higher console presets.'),
    control: 'segmented',
    choices: [
      ['series-s', t('Series S')],
      ['series-x', t('Series X')],
    ],
  },
  {
    key: 'rt',
    label: t('Ray Tracing (Advanced)'),
    description:
      t('GTA VI requires hardware ray tracing for lighting. Turning RT Off is only for GPUs without DXR and causes broken lighting and blown-out bloom.'),
    control: 'segmented',
    choices: [
      ['hardware', t('Hardware')],
      ['off', t('Off')],
    ],
  },
  {
    key: 'useMfgUnlocker',
    label: t('Built-in MFG-Unlocker'),
    description: t('Automatically unlocks native Streamline DLSS Frame Generation (2×–4×) on GeForce RTX 20/30/40 GPUs.'),
    control: 'toggle',
  },
  {
    key: 'perfOverlay',
    label: t('Performance Overlay'),
    description: t('Shows frame time, FPS, and VRAM usage on screen (toggle anytime with F3).'),
    control: 'toggle',
  },
  {
    key: 'ultrawide',
    label: t('Ultrawide'),
    description: t('Loads the bundled VI-Ultrawide mod by outcome: renders at your monitor\'s own resolution (21:9, 32:9) with the HUD and menus fitted to it. Options in ultrawide\\uw-options.ini.'),
    control: 'toggle',
  },
  {
    key: 'skipIntro',
    label: t('Skip Intro Movies'),
    description: t('Jumps straight past startup logos to the title screen.'),
    control: 'toggle',
  },
  {
    key: 'lazyPipelines',
    label: t('Lazy Pipeline Compilation'),
    description: t('Developer/benchmark shortcut — keep Off for normal gameplay to avoid 2–8s single-threaded compile freezes.'),
    control: 'toggle',
  },
  {
    key: 'subrenderWorkers',
    label: t('Subrender Workers'),
    description: t('Command recording threads. Recommended: 5–8 workers.'),
    control: 'select',
    choices: pairChoices(...Array.from({ length: 16 }, (_, i) => String(i + 1))),
  },
  {
    key: 'dlssPreset',
    label: t('DLSS Render Preset'),
    description: t('Transformer / CNN render preset for DLSS. Layer defaults to Preset K.'),
    control: 'select',
    choices: [['default', t('Default (K)')], ...pairChoices('M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A')],
  },
  {
    key: 'dlssInt8',
    label: t('DLSS INT8 Acceleration (RTX 20/30)'),
    description: t('Hardware INT8 Tensor Core kernels for DLSS SR & Ray Reconstruction on RTX 20/30 GPUs (dlssg_sm86). Auto accelerates RR (all modes) & SR Performance/Ultra Perf; Preset M/L forces INT8 on all quality modes including Quality. With the MFG Unlocker on, the INT8 package does DLSS frame generation itself and the Unlocker is not loaded (the two crash together).'),
    control: 'select',
    choices: [
      ['off', t('Off (Stock FP16)')],
      ['auto-precision', t('Auto · Precision (INT8)')],
      ['auto-performance', t('Auto · Performance (INT8 2:4)')],
      ['m-int8', t('Preset M · Precision (INT8)')],
      ['m-perf', t('Preset M · Performance (INT8 2:4)')],
      ['l-int8', t('Preset L · Precision (INT8)')],
      ['l-perf', t('Preset L · Performance (INT8 2:4)')],
    ],
  },
  {
    key: 'mipBias',
    label: t('Texture Mip Bias'),
    description: t('Overrides layer texture mip bias. Negative values make textures sharper.'),
    control: 'decimal',
    placeholder: t('Auto'),
  },
  {
    key: 'streamBudget',
    label: t('Stream Budget'),
    description: t('Caps texture and geometry streaming memory requested by the title.'),
    control: 'integer',
    min: 1,
    placeholder: t('Default'),
    unit: 'MB',
  },
  {
    key: 'cardBudget',
    label: t('Card VRAM Budget'),
    description: t('Caps the VRAM allocation budget used by the compatibility layer.'),
    control: 'integer',
    min: 1,
    placeholder: t('Default'),
    unit: 'MB',
  },
  {
    key: 'dstorageCacheGb',
    label: t('DirectStorage Cache Cap'),
    description: t('Maximum decoded data kept in the DirectStorage disk cache.'),
    control: 'integer',
    min: 0,
    placeholder: '256',
    unit: 'GB',
  },
  {
    key: 'mfgUnlocker',
    label: t('Custom MFG-Unlocker DLL'),
    description: t('Optional override DLL path. Leave blank to use the built-in verified mfg/MFGUnlocker.dll.'),
    control: 'dll',
  },
  {
    key: 'ultimateEdition',
    label: t('Ultimate Edition'),
    description: t('Owned add-on entitlement · 9PN4LLBR8RCH'),
    control: 'toggle',
  },
  {
    key: 'viceCityPack',
    label: t('Vice City Pack'),
    description: t('Owned add-on entitlement · 9PLVSSH8849X'),
    control: 'toggle',
  },
]

export const settingsTabs: { id: SettingsTab; label: string }[] = [
  { id: 'graphics', label: t('Graphics') },
  { id: 'upscaling', label: t('Upscaling & Frame Gen') },
  { id: 'keybinds', label: t('Keybinds') },
  { id: 'game', label: t('Game & Paths') },
  { id: 'advanced', label: t('Advanced') },
]

export interface KeybindActionMeta {
  key: string
  label: string
  pad: string
  description: string
}

export interface KeybindGroupMeta {
  title: string
  collapsible?: boolean
  actions: KeybindActionMeta[]
}

export const sprintModeOptions: SegmentedOption[] = [
  { value: 'tap', label: t('Tap A') },
  { value: 'holda', label: t('Hold A') },
  { value: 'click', label: t('Click LS') },
  { value: 'hold', label: t('Hold LS') },
]

export const promptStyleOptions: SegmentedOption[] = [
  { value: 'auto', label: t('Auto (PC)') },
  { value: 'keys', label: t('PC Keys') },
  { value: 'xbox', label: t('Xbox') },
  { value: 'playstation', label: t('PlayStation') },
]

export const autoCenterOptions: SegmentedOption[] = [
  { value: 'auto', label: t('Auto (1.5s)') },
  { value: 'off', label: t('Off') },
  { value: 'on', label: t('Stock') },
]

export const keybindGroups: KeybindGroupMeta[] = [
  {
    title: t('Native PC Actions'),
    actions: [
      { key: 'Headlights', label: t('Headlights'), pad: 'Native', description: t('Toggles vehicle headlights without ducking (H by default).') },
      { key: 'QuickThrow', label: t('Quick Throw / Detonate'), pad: 'Native', description: t('Throws equipped throwable while aiming and detonates explosives (G by default).') },
      { key: 'SwitchShoulder', label: t('Swap Camera Shoulder'), pad: 'Native', description: t('Swaps left/right aiming shoulder without jumping (X by default).') },
      { key: 'Dive', label: t('Dive Underwater'), pad: 'Native', description: t('Dives underwater while swimming (Ctrl by default).') },
      { key: 'VehicleAim', label: t('Drive-By Aim'), pad: 'Native', description: t('Aims from cars and boats without braking or opening the Weapon Wheel (RMB by default).') },
      { key: 'Focus', label: t('Focus / Special Ability'), pad: 'LS+RS', description: t('Single-button Focus / Special trigger (CapsLock or Mouse4 by default).') },
    ],
  },
  {
    title: t('Vehicles & Aircraft'),
    actions: [
      { key: 'Handbrake', label: t('Handbrake'), pad: 'Car A', description: t('Car handbrake while driving; Space stays Jump on foot and boats.') },
      { key: 'AircraftYawLeft', label: t('Aircraft Yaw Left'), pad: 'Air X', description: t('Rudder yaw left while flying planes, helicopters, or blimps (Q by default).') },
      { key: 'AircraftYawRight', label: t('Aircraft Yaw Right'), pad: 'Air B', description: t('Rudder yaw right while flying planes, helicopters, or blimps (E by default).') },
    ],
  },
  {
    title: t('Movement & Sprint'),
    actions: [
      { key: 'MoveUp', label: t('Move Forward / Accelerate'), pad: 'LS Up', description: t('Walk, run, or accelerate vehicles forward.') },
      { key: 'MoveDown', label: t('Move Backward / Brake'), pad: 'LS Down', description: t('Walk backward or brake/reverse vehicles.') },
      { key: 'MoveLeft', label: t('Move Left / Steer Left'), pad: 'LS Left', description: t('Strafe or steer left.') },
      { key: 'MoveRight', label: t('Move Right / Steer Right'), pad: 'LS Right', description: t('Strafe or steer right.') },
      { key: 'Sprint', label: t('Auto-Sprint Key (Optional)'), pad: 'Sprint', description: t('Optional extra auto-sprint key (Shift already sprints via A on Classic scheme).') },
    ],
  },
  {
    title: t('Combat & Actions'),
    actions: [
      { key: 'RT', label: t('Fire / Attack'), pad: 'RT', description: t('Primary trigger (shoot on foot, fire in vehicles).') },
      { key: 'LT', label: t('Aim / Brake'), pad: 'LT', description: t('Left trigger (aim on foot, cinematic speed down).') },
      { key: 'A', label: t('Run / Sprint / Confirm'), pad: 'A', description: t('Hold Shift to run/sprint on Classic scheme; Enter confirms menus.') },
      { key: 'B', label: t('Reload / Cancel / Melee'), pad: 'B', description: t('Reload weapon, melee, or go back in menus.') },
      { key: 'X', label: t('Jump / Climb / Boat Jump'), pad: 'X', description: t('Jump, climb, boat jump, or Cinematic Auto Drive.') },
      { key: 'Y', label: t('Enter / Exit Vehicle'), pad: 'Y', description: t('Enter, hijack, or exit vehicles.') },
      { key: 'LB', label: t('Weapon Wheel'), pad: 'LB', description: t('Hold Tab for Weapon Wheel (mouse selects; scroll cycles items).') },
      { key: 'RB', label: t('Cover / Car Fire'), pad: 'RB', description: t('Take cover on foot or fire from vehicles.') },
      { key: 'LS', label: t('Crouch / Horn / Gear'), pad: 'LS', description: t('Crouch on foot, horn in cars, landing gear in aircraft.') },
      { key: 'RS', label: t('Look Behind'), pad: 'RS', description: t('Look behind on foot and in vehicles (C or Middle Click).') },
    ],
  },
  {
    title: t('Menus & D-Pad'),
    actions: [
      { key: 'Menu', label: t('Pause Menu'), pad: 'Menu', description: t('Opens the game pause menu and map.') },
      { key: 'View', label: t('Change Camera'), pad: 'View', description: t('Cycles camera distance and first-person view.') },
      { key: 'DpadUp', label: t('D-Pad Up / Phone'), pad: 'D-Up', description: t('Opens phone / navigates up.') },
      { key: 'DpadDown', label: t('D-Pad Down'), pad: 'D-Down', description: t('Character wheel / radar zoom.') },
      { key: 'DpadLeft', label: t('D-Pad Left'), pad: 'D-Left', description: t('Left contextual action / radio.') },
      { key: 'DpadRight', label: t('Interact / D-Pad Right'), pad: 'D-Right', description: t('Context interact, partner menu, and headlights fallback (E or Right).') },
    ],
  },
  {
    title: t('Minigame Right-Stick Controls'),
    collapsible: true,
    actions: [
      { key: 'RightStickMouse', label: t('Hold for Mouse Right-Stick'), pad: '360° RS', description: t('Hold Alt to steer the 360° Right Stick with mouse during hotwiring, lockpicking, or fishing (auto-activates in detected minigames).') },
      { key: 'LookUp', label: t('Right Stick Up'), pad: 'RS Up', description: t('Keyboard Right Stick up fallback (I by default).') },
      { key: 'LookDown', label: t('Right Stick Down'), pad: 'RS Down', description: t('Keyboard Right Stick down fallback (K by default).') },
      { key: 'LookLeft', label: t('Right Stick Left'), pad: 'RS Left', description: t('Keyboard Right Stick left fallback (J by default).') },
      { key: 'LookRight', label: t('Right Stick Right'), pad: 'RS Right', description: t('Keyboard Right Stick right fallback (L by default).') },
    ],
  },
]

/** Player-facing primary Graphics tab fields (in clean player priority order). */
export const graphicsTabFields: string[] = [
  'console',
  'display_mode',
  'hdr',
  'resolution',
  'ultrawide',
  'frame_rate',
  'texture_detail',
  'gamma',
  'perfOverlay',
]

/** Post-processing & screen effect toggles shown under Graphics. */
export const postfxFields: string[] = [
  'motion_blur',
  'depth_of_field',
  'vignette',
  'aim_vignette',
  'dark_edges',
  'heat_haze',
]

/** Dedicated Upscaling & Frame Gen tab fields. */
export const upscalingTabFields: string[] = [
  'upscaler',
  'upscaler_mode',
  'dlssPreset',
  'ray_reconstruction',
  'dlssInt8',
  'upscaler_sharpening',
  'upscaler_sharpener',
  'frame_generation',
  'frame_generator',
  'useMfgUnlocker',
  'reflex',
]

/** Game & everyday paths tab (launch preference + core user directories). */
export const gameTabLaunchFields: string[] = ['skipIntro']
export const gameTabPathKeys: (keyof Paths)[] = ['gameDir', 'leonidaExe', 'dataDir', 'cacheDir', 'bindings']

/** Advanced tuning fields moved cleanly out of everyday tabs. */
export const advancedEngineFields: string[] = [
  'rt',
  'lazyPipelines',
  'subrenderWorkers',
  'mipBias',
  'streamBudget',
  'cardBudget',
  'dstorageCacheGb',
  'scaling_mode',
  'taa',
  'motion_blur_limit',
  'motion_blur_scale',
  'sync_interval',
]

export const advancedOverrideFields: string[] = ['mfgUnlocker', 'ultimateEdition', 'viceCityPack']

/** Friendly player-facing description overrides for common settings.ini fields. */
export const friendlyDescriptions: Record<string, string> = {
  display_mode: t('Borderless fills the whole monitor with Direct Flip and instant Alt+Tab (default). Windowed uses a standard movable frame. Alt+Enter toggles anytime.'),
  hdr: t('HDR10 output (BT.2020 PQ). Requires Windows HDR enabled on an HDR display; falls back cleanly to SDR otherwise (applies on next launch).'),
  resolution: t('Output display resolution.'),
  frame_rate: t('Target frame-rate cap. Leave Auto or pick 60 for smooth pacing.'),
  upscaler: t('Render at a lower internal resolution and reconstruct cleanly with DLSS or FSR.'),
  upscaler_mode: t('Higher quality renders more native pixels; Performance gives more FPS.'),
  ray_reconstruction: t('Replaces built-in spatial RT denoisers with NVIDIA DLSS Ray Reconstruction (Preset F). Requires nvngx_dlssd.dll in Runtimes.'),
  upscaler_sharpening: t('Post-upscale sharpening strength (HDR-safe AMD RCAS/CAS for DLSS, built-in RCAS for FSR).'),
  upscaler_sharpener: t('DLSS sharpening filter: RCAS prevents halos and damps RT grain (default); CAS adds extra micro-contrast pop.'),
  frame_generation: t('Inserts generated frames between rendered frames for smoother motion.'),
  frame_generator: t('DLSS uses NVIDIA Streamline (highest image quality); FSR works on any GPU.'),
  reflex: t('Reduces input latency, especially helpful with DLSS Frame Generation.'),
  texture_detail: t('Lowering texture detail saves VRAM on 8 GB GPUs.'),
  motion_blur: t('Camera and object motion blur.'),
  depth_of_field: t('Experimental. Off keeps distant scenes and backgrounds sharp (applies on next launch).'),
  vignette: t('Experimental. Off removes corner darkening; uses translated composite shader on next launch.'),
  aim_vignette: t('Experimental (build 1.0.2.1). Off removes extra dark vignette when aiming or driving fast.'),
  dark_edges: t('Experimental (partial). Off removes dark top/bottom/side screen gradients; re-enable if blocky artifacts appear.'),
  heat_haze: t('Experimental. Off skips heat shimmer distortion in early composite & scattering while keeping sky/atmosphere intact.'),
  gamma: t('Display brightness curve. Auto matches the console default (2.40).'),
}

export interface SegmentedOption {
  value: string
  label: string
  matches?: string[]
}

export const segmentedTitleControls: Record<string, SegmentedOption[]> = {
  display_mode: [
    { value: 'default', label: t('Borderless'), matches: ['default', 'borderless'] },
    { value: 'windowed', label: t('Windowed') },
  ],
  hdr: [
    { value: 'default', label: t('Off'), matches: ['default', 'off'] },
    { value: 'on', label: t('On') },
  ],
  frame_rate: [
    { value: 'default', label: t('Auto') },
    { value: '30', label: '30' },
    { value: '40', label: '40' },
    { value: '60', label: '60' },
  ],
  upscaler: [
    { value: 'default', label: t('Auto') },
    { value: 'off', label: t('Off') },
    { value: 'dlss', label: 'DLSS' },
    { value: 'fsr', label: 'FSR' },
  ],
  ray_reconstruction: [
    { value: 'off', label: t('Off'), matches: ['default', 'off'] },
    { value: 'on', label: t('On') },
  ],
  upscaler_sharpener: [
    { value: 'default', label: 'RCAS', matches: ['default', 'rcas'] },
    { value: 'cas', label: 'CAS' },
  ],
  frame_generation: [
    { value: 'default', label: t('Off'), matches: ['default', 'off'] },
    { value: '2x', label: '2×' },
    { value: '3x', label: '3×' },
    { value: '4x', label: '4×' },
  ],
  frame_generator: [
    { value: 'default', label: t('Auto') },
    { value: 'dlss', label: 'DLSS' },
    { value: 'fsr', label: 'FSR' },
  ],
  reflex: [
    { value: 'default', label: t('Auto') },
    { value: 'off', label: t('Off') },
    { value: 'on', label: t('On') },
    { value: 'boost', label: t('Boost') },
  ],
  texture_detail: [
    { value: 'default', label: t('Full'), matches: ['default', 'full'] },
    { value: '1 level down', label: t('−1 Level') },
    { value: '2 levels down', label: t('−2 Levels') },
  ],
  taa: [
    { value: 'default', label: t('Auto') },
    { value: '0', label: t('Off (0)') },
    { value: '1', label: '1' },
    { value: '2', label: '2' },
  ],
  motion_blur: [
    { value: 'default', label: t('Auto') },
    { value: 'off', label: t('Off') },
    { value: 'on', label: t('On') },
  ],
}

export function isBinarySwitchDef(def: Definition): boolean {
  return def.choices.length === 2 && def.choices[0] === 'off' && def.choices[1] === 'on'
}

export function advancedGroup({ key }: Definition): string {
  if (key.includes('shadow') || key.startsWith('rt_') || key === 'bvh_quality') return t('Shadows & Ray Tracing')
  if (
    /(lighting|illumination|transmission|subsurface|volumetrics|lens_flares|timecycle)/.test(key) &&
    !key.startsWith('water_')
  ) {
    return t('Lighting & Global Illumination')
  }
  if (/(water|mirror|reflection|ssro)/.test(key)) return t('Water & Reflections')
  if (key.startsWith('vehicle_') || key.startsWith('ped_')) return t('World, Vehicles & Peds')
  if (/(lod|texture|tex_|mip|cull|imposter)/.test(key) && !key.startsWith('weapon_')) return t('LOD & Streaming')
  return t('World, Vehicles & Peds')
}

export const advancedGroups = [
  t('Shadows & Ray Tracing'),
  t('Lighting & Global Illumination'),
  t('Water & Reflections'),
  t('LOD & Streaming'),
  t('World, Vehicles & Peds'),
]

export const runtimeHighlights: Record<string, string> = {
  agility: t('Core D3D12'),
  sdl: t('Window & Input'),
  dlss: t('RTX Upscaling'),
  'dlss-rr': t('RTX Ray Reconstruction'),
  'dlss-int8': t('RTX 20/30 INT8 Acceleration'),
  fsr: t('Universal FSR'),
  streamline: t('DLSS Frame Gen + Reflex'),
  mfg: t('RTX 20/30/40 DLSS FG Unlocker'),
}

/* Crisp 1.5px stroke monochrome SVG icons (100% inline, CSP 'self' compliant) */
export const icons = {
  alert: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>`,
  setup: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 1.8 13.2 4v3.6c0 3.1-2.2 5.6-5.2 6.6-3-1-5.2-3.5-5.2-6.6V4L8 1.8Z"/><path d="m5.6 8 1.7 1.7 3.2-3.4"/></svg>`,
  brand: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><path d="M7.5 7.5 12 16.5l4.5-9" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  play: `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M4.2 2.8a.6.6 0 0 1 .9-.52l8.1 4.8a.6.6 0 0 1 0 1.04l-8.1 4.8a.6.6 0 0 1-.9-.52V2.8Z"/></svg>`,
  stop: `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><rect x="3.5" y="3.5" width="9" height="9" rx="1.2"/></svg>`,
  shaders: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2.2 13.5 5.4v5.2L8 13.8 2.5 10.6V5.4L8 2.2Z"/><path d="M2.5 5.4 8 8.6l5.5-3.2M8 8.6v5.2"/></svg>`,
  settings: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M2.5 4.2h11M2.5 8h11M2.5 11.8h11"/><circle cx="5.5" cy="4.2" r="1.5" fill="var(--bg-elevated)"/><circle cx="10.5" cy="8" r="1.5" fill="var(--bg-elevated)"/><circle cx="6.8" cy="11.8" r="1.5" fill="var(--bg-elevated)"/></svg>`,
  runtimes: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2 13.5 5 8 8 2.5 5 8 2Z"/><path d="M2.5 8 8 11l5.5-3"/><path d="M2.5 11 8 14l5.5-3"/></svg>`,
  console: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="2.5" width="12" height="11" rx="1.8"/><path d="M4.8 6.4 7 8.4l-2.2 2M8.4 10.4h2.8"/></svg>`,
  palette: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><circle cx="8" cy="8" r="5.8"/><path d="M8 2.2a5.8 5.8 0 0 1 0 11.6V2.2Z" fill="currentColor"/></svg>`,
  search: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><circle cx="7.2" cy="7.2" r="4.5"/><path d="m10.8 10.8 2.8 2.8"/></svg>`,
  revert: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 5.5H10a3.5 3.5 0 1 1 0 7H6.5"/><path d="M6.2 3.2 3.8 5.5l2.4 2.3"/></svg>`,
  folder: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 4.2A1.2 1.2 0 0 1 3.2 3h3l1.3 1.5h5.3A1.2 1.2 0 0 1 14 5.7v6.1a1.2 1.2 0 0 1-1.2 1.2H3.2A1.2 1.2 0 0 1 2 11.8V4.2Z"/></svg>`,
  copy: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1.2"/><path d="M10.5 5.5V3.7A1.2 1.2 0 0 0 9.3 2.5H3.7a1.2 1.2 0 0 0-1.2 1.2v5.6a1.2 1.2 0 0 0 1.2 1.2h1.8"/></svg>`,
  check: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m3.5 8.4 3 3 6-6.4"/></svg>`,
  shieldCheck: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2 13 4v4c0 3.1-2.1 5.1-5 6-2.9-.9-5-2.9-5-6V4l5-2Z"/><path d="m5.8 8.1 1.5 1.5 3.1-3.3"/></svg>`,
  chevron: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m4.5 6.2 3.5 3.6 3.5-3.6"/></svg>`,
  close: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><path d="m4.2 4.2 7.6 7.6M11.8 4.2l-7.6 7.6"/></svg>`,
  spark: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2.2v11.6M2.2 8h11.6M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6"/></svg>`,
  refresh: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.3-3.4L13 6"/><path d="M13 2.8V6H9.8"/></svg>`,
  download: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2.5v7.8M5 7.5 8 10.6l3-3.1M3 13h10"/></svg>`,
  upload: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 10.5V2.7M5 5.6 8 2.5l3 3.1M3 13h10"/></svg>`,
  info: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="8" r="5.8"/><path d="M8 7.3v3.5"/><circle cx="8" cy="5.1" r=".6" fill="currentColor" stroke="none"/></svg>`,
  arrowRight: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3.5 8h9M8.8 4.2 12.5 8l-3.7 3.8"/></svg>`,
  chat: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1.8 3.6A1.4 1.4 0 0 1 3.2 2.2h6.2a1.4 1.4 0 0 1 1.4 1.4v3.8a1.4 1.4 0 0 1-1.4 1.4H5.6L3.2 10.6V8.8A1.4 1.4 0 0 1 1.8 7.4V3.6Z"/><path d="M12.6 5.6h.2a1.4 1.4 0 0 1 1.4 1.4v3.6a1.4 1.4 0 0 1-1.4 1.4v1.8l-2.4-1.8H7.8a1.4 1.4 0 0 1-1.3-.9"/></svg>`,
  kofi: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.2 4.4h9v5.2a3 3 0 0 1-3 3h-3a3 3 0 0 1-3-3V4.4Z"/><path d="M11.2 5.6h.9a1.9 1.9 0 0 1 0 3.8h-1"/><path d="M6.7 10.2S4.6 9 4.6 7.6a1.05 1.05 0 0 1 2.1-.4 1.05 1.05 0 0 1 2.1.4c0 1.4-2.1 2.6-2.1 2.6Z" fill="currentColor" stroke="none"/></svg>`,
  winMin: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M3.5 8.5h9"/></svg>`,
  winMax: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" aria-hidden="true"><rect x="3.5" y="3.5" width="9" height="9" rx="1"/></svg>`,
  winRestore: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" aria-hidden="true"><rect x="3.2" y="5" width="7.8" height="7.8" rx="1"/><path d="M5.5 5V3.8a1 1 0 0 1 1-1h5.8a1 1 0 0 1 1 1v5.8a1 1 0 0 1-1 1H11"/></svg>`,
  winClose: `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" aria-hidden="true"><path d="m4 4 8 8M12 4l-8 8"/></svg>`,
}
