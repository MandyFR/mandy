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
  { key: 'gameDir', label: 'settings.paths.gameDir.label', hint: 'settings.paths.gameDir.hint' },
  { key: 'leonidaExe', label: 'settings.paths.coreDir.label', hint: 'settings.paths.coreDir.hint', ext: 'exe' },
  { key: 'dataDir', label: 'settings.paths.dataDir.label', hint: 'settings.paths.dataDir.hint' },
  { key: 'cacheDir', label: 'settings.paths.cacheDir.label', hint: 'settings.paths.cacheDir.hint' },
  {
    key: 'shaderReplace',
    label: 'settings.advanced.replDir.label',
    hint: 'settings.advanced.replDir.hint',
    optional: true,
    advanced: true,
  },
]

export type LaunchControl = 'segmented' | 'select' | 'toggle' | 'integer' | 'dll' | 'text'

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

/** The counts the game takes (config.rs `WORKERS`). */
export const WORKERS = ['5', '6', '7', '8'] as const

export const LAUNCH_FIELDS: readonly LaunchField[] = [
  {
    key: 'engine',
    label: 'settings.paths.engine.label',
    hint: 'settings.paths.engine.hint',
    control: 'segmented',
    choices: ['usual', 'native'],
  },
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
  // The connected displays are choices too (`displayChoices`).
  {
    key: 'gameDisplay',
    label: 'settings.graphics.gameDisplay.label',
    hint: 'settings.graphics.gameDisplay.hint',
    control: 'select',
    choices: ['last', 'primary'],
  },
  {
    key: 'resolution',
    label: 'settings.graphics.resolution.label',
    hint: 'settings.graphics.resolution.hint',
    control: 'select',
  },
  {
    key: 'totalFrameRate',
    label: 'settings.graphics.totalFrameRate.label',
    hint: 'settings.graphics.totalFrameRate.hint',
    control: 'select',
    choices: ['default', 'auto', '60', '90', '116', '120', '138', '144', '158', '165', '180', '224', '240'],
  },
  {
    key: 'useMfgUnlocker',
    label: 'settings.upscaling.useMfgUnlocker.label',
    hint: 'settings.upscaling.useMfgUnlocker.hint',
    control: 'toggle',
  },
  {
    key: 'subrenderWorkers',
    label: 'settings.advanced.workers.label',
    hint: 'settings.advanced.workers.hint',
    control: 'select',
    choices: WORKERS,
  },
  {
    key: 'dlssPreset',
    label: 'settings.upscaling.dlssPreset.label',
    hint: 'settings.upscaling.dlssPreset.hint',
    control: 'select',
    choices: ['default', 'M', 'L', 'K', 'J', 'E', 'D', 'C', 'B', 'A'],
  },
  {
    key: 'streamBudget',
    label: 'settings.advanced.streamBudget.label',
    hint: 'settings.advanced.streamBudget.hint',
    control: 'integer',
    min: 1,
    unit: 'MB',
  },
  {
    key: 'cardBudget',
    label: 'settings.advanced.vramBudget.label',
    hint: 'settings.advanced.vramBudget.hint',
    control: 'integer',
    min: 1,
    unit: 'MB',
  },
  {
    key: 'dstorageCacheGb',
    label: 'settings.advanced.dsCache.label',
    hint: 'settings.advanced.dsCache.hint',
    control: 'integer',
    min: 0,
    placeholder: '256',
    unit: 'GB',
  },
  {
    key: 'texturesAhead',
    label: 'settings.paths.texturesAhead.label',
    hint: 'settings.paths.texturesAhead.hint',
    control: 'segmented',
    choices: ['no', 'large', 'all'],
  },
  {
    key: 'cardTextures',
    label: 'settings.paths.cardTextures.label',
    hint: 'settings.paths.cardTextures.hint',
    control: 'segmented',
    choices: ['no', '8', '16', '32', 'all'],
  },
  {
    key: 'mfgUnlocker',
    label: 'settings.advanced.mfgDll.label',
    hint: 'settings.advanced.mfgDll.hint',
    control: 'dll',
  },
  {
    key: 'advanced',
    label: 'settings.advanced.raw.label',
    hint: 'settings.advanced.raw.hint',
    control: 'text',
  },
]
