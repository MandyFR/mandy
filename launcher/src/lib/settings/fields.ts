import type { LaunchOptions, Paths } from '../backend/types'
import type { MessageId } from '../i18n/index.svelte'

/** A path of the configuration (legacy `pathFields`); the texts are the ids of the layout row that shows it. */
export interface PathField {
  key: keyof Paths
  label: MessageId
  hint?: MessageId
  /** The path may be left empty. */
  optional?: boolean
  advanced?: boolean
  /** The file extension the picker asks for; none means a folder. */
  ext?: string
}

export const PATH_FIELDS: readonly PathField[] = [
  { key: 'gameDir', label: 'settings.paths.gameDir.label' },
  { key: 'leonidaExe', label: 'settings.paths.coreDir.label', hint: 'settings.paths.coreDir.hint', ext: 'exe' },
  { key: 'dataDir', label: 'settings.paths.dataDir.label' },
  { key: 'cacheDir', label: 'settings.paths.cacheDir.label' },
  { key: 'shaderReplace', label: 'settings.advanced.replDir.label', optional: true, advanced: true },
]

export type LaunchControl = 'segmented' | 'select' | 'toggle' | 'integer' | 'decimal' | 'dll' | 'text'

/** A launch option (legacy `launchFields`); the texts are the ids of the layout row that shows it. */
export interface LaunchField {
  key: keyof LaunchOptions
  label: MessageId
  hint?: MessageId
  control: LaunchControl
  /** The values the backend accepts (config.rs `validate`). */
  choices?: readonly string[]
  placeholder?: string
  unit?: 'MB' | 'GB'
  min?: number
  max?: number
}

const workers = Array.from({ length: 16 }, (_, i) => String(i + 1))

export const LAUNCH_FIELDS: readonly LaunchField[] = [
  {
    key: 'console',
    label: 'settings.graphics.console.label',
    hint: 'settings.graphics.console.hint',
    control: 'segmented',
    choices: ['series-s', 'series-x'],
  },
  {
    key: 'displayMode',
    label: 'settings.graphics.displayMode.label',
    hint: 'settings.graphics.displayMode.hint',
    control: 'segmented',
    choices: ['default', 'borderless', 'windowed'],
  },
  {
    key: 'hdr',
    label: 'settings.graphics.hdr.label',
    hint: 'settings.graphics.hdr.hint',
    control: 'segmented',
    choices: ['default', 'on', 'off'],
  },
  { key: 'resolution', label: 'settings.graphics.resolution.label', control: 'select' },
  { key: 'ultrawide', label: 'settings.graphics.ultrawide.label', control: 'toggle' },
  { key: 'rt', label: 'settings.advanced.rt.label', control: 'segmented', choices: ['hardware', 'off'] },
  {
    key: 'useMfgUnlocker',
    label: 'settings.upscaling.useMfgUnlocker.label',
    hint: 'settings.upscaling.useMfgUnlocker.hint',
    control: 'toggle',
  },
  { key: 'skipIntro', label: 'settings.paths.skipIntro.label', control: 'toggle' },
  {
    key: 'lazyPipelines',
    label: 'settings.advanced.lazy.label',
    hint: 'settings.advanced.lazy.hint',
    control: 'toggle',
  },
  { key: 'subrenderWorkers', label: 'settings.advanced.workers.label', control: 'select', choices: workers },
  {
    key: 'dlssPreset',
    label: 'settings.upscaling.dlssPreset.label',
    control: 'select',
    choices: ['default', 'M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A'],
  },
  {
    key: 'dlssInt8',
    label: 'settings.upscaling.dlssInt8.label',
    hint: 'settings.upscaling.dlssInt8.hint',
    control: 'select',
    choices: ['off', 'auto-precision', 'auto-performance', 'm-int8', 'm-perf', 'l-int8', 'l-perf'],
  },
  { key: 'mipBias', label: 'settings.advanced.mipBias.label', control: 'decimal' },
  { key: 'streamBudget', label: 'settings.advanced.streamBudget.label', control: 'integer', min: 1, unit: 'MB' },
  { key: 'cardBudget', label: 'settings.advanced.vramBudget.label', control: 'integer', min: 1, unit: 'MB' },
  {
    key: 'dstorageCacheGb',
    label: 'settings.advanced.dsCache.label',
    control: 'integer',
    min: 0,
    placeholder: '256',
    unit: 'GB',
  },
  { key: 'mfgUnlocker', label: 'settings.advanced.mfgDll.label', control: 'dll' },
  { key: 'ultimateEdition', label: 'settings.advanced.ultimate.label', control: 'toggle' },
  { key: 'viceCityPack', label: 'settings.advanced.vicecity.label', control: 'toggle' },
  {
    key: 'advanced',
    label: 'settings.advanced.raw.label',
    hint: 'settings.advanced.raw.hint',
    control: 'text',
  },
]
