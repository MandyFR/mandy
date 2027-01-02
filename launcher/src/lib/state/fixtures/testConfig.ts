import type { Bootstrap, Config, LaunchOptions } from '../../backend/types'

export const TEST_LAUNCH: LaunchOptions = {
  engine: 'usual',
  engineChosen: false,
  console: 'series-x',
  resolution: 'default',
  streamBudget: null,
  cardBudget: null,
  dlssPreset: 'default',
  subrenderWorkers: 8,
  dstorageCacheGb: null,
  texturesAhead: 'no',
  cardTextures: 'no',
  cardTexturesDir: '',
  useMfgUnlocker: false,
  mfgUnlocker: '',
  displayMode: 'default',
  gameDisplay: 'last',
  gameDisplayName: '',
  totalFrameRate: 'default',
  advanced: '',
  linuxRunner: 'auto',
  useGamemode: false,
  withoutMods: false,
}

/** A configuration with every path set. */
export function testConfig(): Config {
  return {
    paths: {
      gameDir: 'C:/game',
      leonidaExe: 'C:/game/leonida.exe',
      dataDir: 'C:/data',
      cacheDir: 'C:/cache',
      shaderReplace: '',
      winePrefix: '',
      protonPath: '',
    },
    launch: structuredClone(TEST_LAUNCH),
    theme: { preset: 'mandy', colors: {} },
    language: '',
    shortcutsAsked: true,
  }
}

export function testBoot(config: Config = testConfig()): Bootstrap {
  return {
    appVersion: '1.0.0',
    config,
    configPath: 'C:/cfg.json',
    defaultLaunch: structuredClone(TEST_LAUNCH),
    definitions: [],
    notice: null,
  }
}
