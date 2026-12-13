import type { Bootstrap, Config, LaunchOptions } from '../../backend/types'

export const TEST_LAUNCH: LaunchOptions = {
  console: 'series-x',
  resolution: 'default',
  skipIntro: true,
  streamBudget: null,
  cardBudget: null,
  ultimateEdition: false,
  viceCityPack: false,
  dlssPreset: 'default',
  dlssInt8: 'off',
  rt: 'hardware',
  mipBias: null,
  subrenderWorkers: 8,
  lazyPipelines: false,
  ultrawide: false,
  dstorageCacheGb: null,
  useMfgUnlocker: false,
  mfgUnlocker: '',
  dlssNr: false,
  dlssNrStrength: 'default',
  displayMode: 'default',
  hdr: 'default',
  advanced: '',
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
    },
    launch: structuredClone(TEST_LAUNCH),
    theme: { preset: 'mandy', colors: {} },
    language: '',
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
