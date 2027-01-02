import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Bootstrap, Config, LaunchOptions, Values } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { SETTING_WRITE_DELAY_MS, SettingsStore } from './settings.svelte'

const launch: LaunchOptions = {
  engine: 'usual',
  engineChosen: false,
  console: 'series-s',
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

const config: Config = {
  paths: {
    gameDir: 'C:/game',
    leonidaExe: 'C:/game/leonida.exe',
    dataDir: 'C:/data',
    cacheDir: 'C:/cache',
    shaderReplace: '',
    winePrefix: '',
    protonPath: '',
  },
  launch,
  theme: { preset: 'mandy', colors: { accent: '#ff0066' } },
  language: '',
  shortcutsAsked: true,
}

const boot = (overrides: Partial<Bootstrap> = {}): Bootstrap => ({
  appVersion: '1.0.0',
  config: structuredClone(config),
  configPath: 'C:/cfg.json',
  defaultLaunch: structuredClone(launch),
  definitions: [
    {
      key: 'upscaler',
      label: 'Upscaler',
      description: '',
      choices: ['off', 'dlss'],
      defaultDetail: null,
      advanced: false,
      launchOnly: false,
    },
    {
      key: 'first_person',
      label: 'First person',
      description: '',
      choices: ['off', 'on'],
      defaultDetail: null,
      advanced: false,
      launchOnly: false,
    },
    {
      key: 'texture_quality',
      label: 'Texture quality',
      description: '',
      choices: ['low'],
      defaultDetail: null,
      advanced: true,
      launchOnly: false,
    },
  ],
  notice: null,
  ...overrides,
})

function deferred<T = void>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

/** `file` is settings.ini as the fake backend holds it: loaded as it is, and changed by every save. */
function setup(
  commandOverrides: Record<string, unknown> = {},
  bootOverrides: Partial<Bootstrap> = {},
  file: Values = {},
  onGameNear?: (folder: string) => void,
) {
  let inFlight = 0
  let maxInFlight = 0
  const commands = {
    saveConfig: vi.fn(async (config: Config) => {
      void config
      inFlight++
      maxInFlight = Math.max(maxInFlight, inFlight)
      await Promise.resolve()
      inFlight--
    }),
    loadSettings: vi.fn(async (): Promise<Values> => ({ ...file })),
    saveSettings: vi.fn(async (_dir: string, changes: Values): Promise<Values> => {
      for (const [key, value] of Object.entries(changes)) {
        if (value === 'default') delete file[key]
        else file[key] = value
      }
      return { ...file }
    }),
    checkPath: vi.fn(async () => undefined),
    ...commandOverrides,
  }
  const store = new SettingsStore({ commands: commands as never, onGameNear }, boot(bootOverrides))
  return { store, commands, maxInFlight: () => maxInFlight }
}

beforeEach(() => {
  localStorage.clear()
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
  i18n.setLang('en')
})

describe('the starting state', () => {
  test('exposes a copy of the bootstrap config, its definitions and the theme read from the preset', () => {
    const { store } = setup()
    expect(store.config).toEqual(config)
    expect(store.definitions).toHaveLength(3)
    expect(store.theme).toBe('sunset')
    expect(store.saving).toBe(false)
    expect(store.error).toBeNull()
    expect(store.values).toEqual({})
  })
  test('the theme follows the preset of the stored config', () => {
    const b = boot()
    b.config.theme.preset = 'obsidian'
    expect(new SettingsStore({ commands: setup().commands as never }, b).theme).toBe('ocean')
  })
  test('a config saved before Display mode reads it at its default, and the next write carries it', async () => {
    const { commands } = setup()
    const b = boot()
    const older = b.config.launch as Partial<LaunchOptions>
    delete older.displayMode
    const store = new SettingsStore({ commands: commands as never }, b)
    expect(store.config.launch.displayMode).toBe('default')
    expect(store.modifiedCount('display')).toBe(0)
    store.setLaunch('dlssPreset', 'K')
    await store.flush()
    const saved = commands.saveConfig.mock.calls[0]![0] as Config
    expect(saved.launch).toMatchObject({ displayMode: 'default', dlssPreset: 'K' })
  })
})

describe('Display mode and HDR', () => {
  test('one is a launch option saved with config.json, the other a setting of settings.ini; both count as changes of Display', async () => {
    const { store, commands } = setup()
    store.setLaunch('displayMode', 'windowed')
    store.setValue('hdr', 'on')
    await store.flush()
    const saved = commands.saveConfig.mock.calls.at(-1)![0] as Config
    expect(saved.launch.displayMode).toBe('windowed')
    expect(store.values.hdr).toBe('on')
    expect(store.modifiedCount('display')).toBe(2)
    await store.resetTab('display')
    expect(store.config.launch.displayMode).toBe('default')
    expect(store.modifiedCount('display')).toBe(0)
  })
})

describe("the resolution, shared with the game's F1 menu in settings.ini", () => {
  /** settings.ini as the real backend keeps it: `resolution = default` stays written (settings.rs `at_launch`). */
  function shared(file: Values) {
    return setup(
      {
        saveSettings: vi.fn(async (_dir: string, changes: Values): Promise<Values> => {
          for (const [key, value] of Object.entries(changes)) {
            if (value === 'default' && key !== 'resolution') delete file[key]
            else file[key] = value
          }
          return { ...file }
        }),
      },
      {},
      file,
    )
  }

  test('a size picked in F1 shows in the launcher once the file is read again (run end, opening the page)', async () => {
    const file: Values = {}
    const { store, commands } = shared(file)
    store.setLaunch('resolution', '2560x1440')
    await store.flush()
    expect(commands.saveSettings).toHaveBeenLastCalledWith('C:/data', { resolution: '2560x1440' })
    expect(file.resolution).toBe('2560x1440')

    // In the game, F1 writes 1920x1080 into settings.ini; the run ends and the launcher reads the file again.
    file.resolution = '1920x1080'
    commands.saveConfig.mockClear()
    await store.loadValues()
    await store.flush()
    expect(store.config.launch.resolution).toBe('1920x1080')
    expect((commands.saveConfig.mock.calls.at(-1)![0] as Config).launch.resolution).toBe('1920x1080')
    // Another setting written by the launcher leaves the F1 choice in the file.
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(file.resolution).toBe('1920x1080')
    expect(store.config.launch.resolution).toBe('1920x1080')

    // F1 back to the title's own size: written as `default`, the launcher follows.
    file.resolution = 'default'
    await store.loadValues()
    expect(store.config.launch.resolution).toBe('default')
  })

  test('on a Mac the console goes the same way, and nowhere else', async () => {
    const f1 = 'menu_style.console'
    const file: Values = { [f1]: 'series-x' }
    const { store } = shared(file)
    store.setLaunch('console', 'series-s')
    await store.loadValues()
    await store.flush()
    expect([file[f1], store.config.launch.console], 'a PC has it in two places').toEqual(['series-x', 'series-s'])

    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)')
    await store.loadValues()
    expect(store.config.launch.console, 'chosen in F1').toBe('series-x')
    store.setLaunch('console', 'series-s')
    await store.flush()
    expect(file[f1], 'chosen here').toBe('series-s')
    agent.mockRestore()
  })

  test('a file without the line (older launcher) keeps the launch option: PLAY writes it there', async () => {
    const { store, commands } = shared({})
    store.setLaunch('resolution', '2560x1440')
    await store.flush()
    commands.loadSettings.mockResolvedValueOnce({})
    await store.loadValues()
    expect(store.config.launch.resolution).toBe('2560x1440')
  })

  test('a change of the row not written yet wins over the file read meanwhile, and a reset writes the default', async () => {
    const file: Values = { resolution: '1280x720' }
    const { store, commands } = shared(file)
    await store.loadValues()
    expect(store.config.launch.resolution).toBe('1280x720')
    store.setLaunch('resolution', '3840x2160')
    await store.loadValues()
    expect(store.config.launch.resolution).toBe('3840x2160')
    await store.flush()
    expect(file.resolution).toBe('3840x2160')

    await store.resetTab('display')
    expect(commands.saveSettings).toHaveBeenLastCalledWith('C:/data', { resolution: 'default' })
    expect(file.resolution).toBe('default')
    expect(store.config.launch.resolution).toBe('default')
  })
})

describe('defaultLaunch', () => {
  test('is the launch options the bootstrap gave as defaults, and a change of the config does not move it', () => {
    const { store } = setup()
    store.setLaunch('console', 'series-x')
    expect(store.defaultLaunch).toEqual(launch)
    expect(store.defaultLaunch.console).toBe('series-s')
  })
})

describe('setGraphicsPreset', () => {
  const player = { reflection_quality: 'low', upscaler: 'dlss', upscaler_mode: 'balanced', frame_generation: '3x' }

  const card = { gpu: 'NVIDIA GeForce RTX 4070' }
  const on = {
    reflection_quality: 'low',
    upscaler: 'dlss',
    upscaler_mode: 'quality',
    frame_generation: '2x',
    frame_generator: 'dlss',
    frame_rate: 'unlimited',
    full_reflections: 'on',
    reflex: 'boost',
    picture_preset: 'ps5-pro',
  }

  test('PS5 Pro writes what it sets, and the console the player had gives everything back', async () => {
    const file: Values = { ...player }
    const { store } = setup({}, {}, file)
    await store.loadValues()
    const before = { ...store.config.launch }
    expect(before.console).toBe('series-s')

    store.setGraphicsPreset('ps5-pro', card)
    await store.flush()
    expect(store.config.launch).toEqual({ ...before, console: 'series-x', dlssPreset: 'default' })
    expect(file).toEqual(on)

    store.setGraphicsPreset('series-s', card)
    await store.flush()
    expect(store.config.launch).toEqual(before)
    expect(file).toEqual(player)
    expect(store.config.ps5ProReplaced).toBeNull()
  })

  test('what the player changed since PS5 Pro stays when he leaves it', async () => {
    const file: Values = { ...player }
    const { store } = setup({}, {}, file)
    await store.loadValues()
    store.setGraphicsPreset('ps5-pro', card)
    store.setValue('upscaler_mode', 'performance')
    store.setValue('reflex', 'default')
    store.setLaunch('dlssPreset', 'M')
    store.setGraphicsPreset('series-x', card)
    await store.flush()
    expect(store.config.launch).toMatchObject({ console: 'series-x', dlssPreset: 'M' })
    expect(file).toEqual({ ...player, upscaler_mode: 'performance' })
  })

  test('chosen twice, or left from the game’s F1 menu in between, it still gives back the player’s own', async () => {
    const file: Values = { ...player }
    const { store } = setup({}, {}, file)
    await store.loadValues()
    store.setGraphicsPreset('ps5-pro', card)
    await store.flush()
    delete file.picture_preset
    await store.loadValues()
    store.setGraphicsPreset('ps5-pro', card)
    await store.flush()
    expect(file).toEqual(on)
    store.setGraphicsPreset('series-x', card)
    await store.flush()
    expect(file).toEqual(player)
  })

  test('what it replaced is saved with config.json, and given back after a restart of the launcher', async () => {
    const file: Values = { ...player }
    const first = setup({}, {}, file)
    await first.store.loadValues()
    first.store.setGraphicsPreset('ps5-pro', card)
    await first.store.flush()
    const saved = first.commands.saveConfig.mock.calls.at(-1)![0]
    const { store } = setup({}, { config: saved }, file)
    await store.loadValues()
    store.setGraphicsPreset('series-x', card)
    await store.flush()
    expect(file).toEqual(player)
    expect(store.config.launch.dlssPreset).toBe('default')
  })

  test('a console set anywhere else (the recommended settings) ends the preset too', async () => {
    const file: Values = { picture_preset: 'ps5-pro' }
    const { store } = setup({}, {}, file)
    await store.loadValues()
    store.setLaunch('console', 'series-s')
    await store.flush()
    expect(file).toEqual({})
  })

  test('Reset on Image ends it, with what it set', async () => {
    const file: Values = {}
    const { store } = setup({}, {}, file)
    store.setGraphicsPreset('ps5-pro', card)
    await store.flush()
    // The preset, DLSS with its mode, 2× with its generator and Reflex; the frame-rate cap is on Display.
    expect(store.modifiedCount('image')).toBe(6)
    expect(store.modifiedCount('display')).toBe(1)
    expect(store.modifiedCount('advanced')).toBe(0)
    await store.resetTab('image')
    expect(store.config.launch.console).toBe('series-s')
    expect(file).toEqual({})
    expect(store.modifiedCount('image')).toBe(0)
    expect(store.modifiedCount('display')).toBe(0)
  })
})

describe('definitions', () => {
  test('a default that is another with the native engine is shown for the engine chosen', () => {
    const { definitions } = boot()
    const { store } = setup(
      {},
      { definitions: [{ ...definitions[0]!, defaultDetail: 'off', nativeDefault: 'dlss' }, definitions[1]!] },
    )
    const defaults = () => store.definitions.map((d) => d.defaultDetail)
    expect(defaults()).toEqual(['off', null])
    store.setLaunch('engine', 'native')
    expect(defaults()).toEqual(['dlss', null])
    store.setLaunch('engine', 'usual')
    expect(defaults()).toEqual(['off', null])
  })
})

describe('loadValues', () => {
  test('reads settings.ini through the data folder', async () => {
    const { store, commands } = setup({ loadSettings: vi.fn(async () => ({ upscaler: 'dlss' })) })
    await store.loadValues()
    expect(commands.loadSettings).toHaveBeenCalledWith('C:/data')
    expect(store.values).toEqual({ upscaler: 'dlss' })
  })
  test('without a data folder there is nothing to read', async () => {
    const b = boot()
    b.config.paths.dataDir = ''
    const { commands } = setup()
    const store = new SettingsStore({ commands: commands as never }, b)
    await store.loadValues()
    expect(commands.loadSettings).not.toHaveBeenCalled()
  })
  test('a failure sets the error and keeps the values', async () => {
    const { store } = setup({
      loadSettings: vi.fn(async () => Promise.reject(new BackendError('load_settings', 'No settings'))),
    })
    await store.loadValues()
    expect(store.error).toBe('No settings')
  })
})

describe('loadValues and the error', () => {
  test('a read that works after a failed one clears the error', async () => {
    const loadSettings = vi
      .fn()
      .mockRejectedValueOnce(new BackendError('load_settings', 'No settings'))
      .mockResolvedValue({ upscaler: 'dlss' })
    const { store } = setup({ loadSettings })
    await store.loadValues()
    expect(store.error).toBe('No settings')
    await store.loadValues()
    expect(store.error).toBeNull()
    expect(store.values).toEqual({ upscaler: 'dlss' })
  })
  test('a read that works does not hide a write that failed', async () => {
    const saveSettings = vi.fn(async () => Promise.reject(new BackendError('save_settings', 'Read-only')))
    const { store } = setup({ saveSettings })
    store.setValue('upscaler', 'dlss')
    await store.flush()
    await store.loadValues()
    expect(store.error).toBe('Read-only')
  })
})

describe('loadValues overtaken', () => {
  test('a read that a newer read overtakes resolves only when the newer one has answered, and the newer answer stands', async () => {
    const first = deferred<Values>()
    const second = deferred<Values>()
    const answers = [first, second]
    const { store } = setup({ loadSettings: vi.fn(() => answers.shift()?.promise) })
    let firstDone = false
    const a = store.loadValues().then(() => (firstDone = true))
    const b = store.loadValues()
    first.resolve({ upscaler: 'old' })
    await vi.advanceTimersByTimeAsync(0)
    expect(firstDone).toBe(false)
    second.resolve({ upscaler: 'new' })
    await Promise.all([a, b])
    expect(firstDone).toBe(true)
    expect(store.values).toEqual({ upscaler: 'new' })
  })
})

describe('setLaunch', () => {
  test('two changes while the first save is pending: two saves, never at the same time, the second with both changes', async () => {
    const first = deferred()
    const calls: LaunchOptions[] = []
    let inFlight = 0
    let max = 0
    const saveConfig = vi.fn(async (cfg: Config) => {
      calls.push(structuredClone(cfg.launch))
      inFlight++
      max = Math.max(max, inFlight)
      if (calls.length === 1) await first.promise
      inFlight--
    })
    const { store } = setup({ saveConfig })
    store.setLaunch('console', 'series-x')
    store.setLaunch('displayMode', 'windowed')
    await vi.advanceTimersByTimeAsync(0)
    expect(saveConfig).toHaveBeenCalledTimes(1)
    expect(store.saving).toBe(true)
    first.resolve()
    await store.flush()
    expect(saveConfig).toHaveBeenCalledTimes(2)
    expect(max).toBe(1)
    expect(calls[1]).toMatchObject({ console: 'series-x', displayMode: 'windowed' })
    expect(store.config.launch).toMatchObject({ console: 'series-x', displayMode: 'windowed' })
    expect(store.saving).toBe(false)
  })
  test('a failed save sets the error and the next one still runs', async () => {
    const saveConfig = vi
      .fn()
      .mockRejectedValueOnce(new BackendError('save_config', 'Disk full'))
      .mockResolvedValue(undefined)
    const { store } = setup({ saveConfig })
    store.setLaunch('dlssPreset', 'K')
    await store.flush()
    expect(store.error).toBe('Disk full')
    store.setLaunch('dlssPreset', 'default')
    await store.flush()
    expect(saveConfig).toHaveBeenCalledTimes(2)
    expect(store.error).toBeNull()
  })
})

describe('saves', () => {
  test('counts the writes that worked, of config.json and of settings.ini, and not the ones that failed', async () => {
    const saveConfig = vi
      .fn()
      .mockRejectedValueOnce(new BackendError('save_config', 'Disk full'))
      .mockResolvedValue(undefined)
    const { store } = setup({ saveConfig })
    expect(store.saves).toBe(0)
    store.setLaunch('dlssPreset', 'K')
    await store.flush()
    expect(store.saves).toBe(0)
    store.setLaunch('dlssPreset', 'default')
    await store.flush()
    expect(store.saves).toBe(1)
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(store.saves).toBe(2)
  })
})

describe('errors of the two write queues', () => {
  test('a settings.ini write that succeeds does not clear the error of a config.json write that failed', async () => {
    const saveConfig = vi.fn().mockRejectedValueOnce(new BackendError('save_config', 'Disk full'))
    const { store } = setup({ saveConfig })
    store.setLaunch('dlssPreset', 'K')
    await vi.advanceTimersByTimeAsync(0)
    expect(store.error).toBe('Disk full')
    store.setValue('upscaler', 'dlss')
    await vi.advanceTimersByTimeAsync(SETTING_WRITE_DELAY_MS)
    await store.flush()
    expect(store.error).toBe('Disk full')
  })
  test('a config.json write that succeeds does not clear the error of a settings.ini write that failed', async () => {
    const saveSettings = vi.fn().mockRejectedValueOnce(new BackendError('save_settings', 'Locked'))
    const { store } = setup({ saveSettings })
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(store.error).toBe('Locked')
    store.setLaunch('dlssPreset', 'K')
    await store.flush()
    expect(store.error).toBe('Locked')
  })
  test('the error goes once the queue that failed writes again', async () => {
    const saveConfig = vi
      .fn()
      .mockRejectedValueOnce(new BackendError('save_config', 'Disk full'))
      .mockResolvedValue(undefined)
    const { store } = setup({ saveConfig })
    store.setLaunch('dlssPreset', 'K')
    await store.flush()
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(store.error).toBe('Disk full')
    store.setLaunch('dlssPreset', 'default')
    await store.flush()
    expect(store.error).toBeNull()
  })
})

describe('setPath', () => {
  test('a path the backend refuses: its text comes back, nothing changes, nothing is saved', async () => {
    const checkPath = vi.fn(async () => Promise.reject(new BackendError('check_path', 'Not a folder')))
    const { store, commands } = setup({ checkPath })
    const result = await store.setPath('gameDir', 'C:/nowhere')
    expect(result).toBe('Not a folder')
    expect(checkPath).toHaveBeenCalledWith('gameDir', 'C:/nowhere')
    expect(store.config.paths.gameDir).toBe('C:/game')
    expect(commands.saveConfig).not.toHaveBeenCalled()
  })
  test('the whole game near the folder chosen is taken in its place, and said', async () => {
    const gameNear = vi.fn(async () => 'D:/Games/The game' as string | null)
    const onGameNear = vi.fn()
    const { store, commands } = setup({ gameNear }, {}, {}, onGameNear)
    expect(await store.setPath('gameDir', 'D:/Games')).toBeNull()
    expect(gameNear).toHaveBeenCalledWith(expect.anything(), 'D:/Games')
    expect(commands.checkPath).toHaveBeenCalledWith('gameDir', 'D:/Games/The game')
    expect(store.config.paths.gameDir).toBe('D:/Games/The game')
    expect(onGameNear).toHaveBeenCalledExactlyOnceWith('D:/Games/The game')
    // Only the game's folder is looked around.
    await store.setPath('cacheDir', 'D:/cache')
    expect(gameNear).toHaveBeenCalledTimes(1)
  })
  test('with no game near, or a search that fails, the folder is judged for what it is', async () => {
    for (const gameNear of [async () => null, () => Promise.reject(new Error('no'))]) {
      const onGameNear = vi.fn()
      const { store, commands } = setup({ gameNear }, {}, {}, onGameNear)
      expect(await store.setPath('gameDir', 'D:/game')).toBeNull()
      expect(commands.checkPath).toHaveBeenCalledWith('gameDir', 'D:/game')
      expect(onGameNear).not.toHaveBeenCalled()
    }
  })
  test('a good path is checked first, then kept and saved', async () => {
    const order: string[] = []
    const { store, commands } = setup({
      checkPath: vi.fn(async () => void order.push('check')),
      saveConfig: vi.fn(async () => void order.push('save')),
    })
    expect(await store.setPath('cacheDir', 'D:/cache')).toBeNull()
    await store.flush()
    expect(order).toEqual(['check', 'save'])
    expect(store.config.paths.cacheDir).toBe('D:/cache')
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
  })
  test('the same path again does nothing', async () => {
    const { store, commands } = setup()
    expect(await store.setPath('gameDir', 'C:/game')).toBeNull()
    expect(commands.checkPath).not.toHaveBeenCalled()
  })
  test('the same path again is asked about once more when it stands refused: fixed on disk since, its error goes', async () => {
    let writable = false
    const checkPath = vi.fn(async () =>
      writable ? undefined : Promise.reject(new BackendError('check_path', 'Cannot write there')),
    )
    const { store } = setup({ checkPath })
    await store.checkSavedPaths()
    expect(store.pathErrors).toMatchObject({ dataDir: 'Cannot write there' })
    writable = true
    expect(await store.setPath('dataDir', 'C:/data')).toBeNull()
    expect(checkPath).toHaveBeenLastCalledWith('dataDir', 'C:/data')
    expect(store.pathErrors.dataDir).toBeUndefined()
  })
  test('the custom MFG Unlocker DLL is a launch option checked as a path', async () => {
    const { store, commands } = setup()
    expect(await store.setPath('mfgUnlocker', 'D:/mfg.dll')).toBeNull()
    await store.flush()
    expect(commands.checkPath).toHaveBeenCalledWith('mfgUnlocker', 'D:/mfg.dll')
    expect(store.config.launch.mfgUnlocker).toBe('D:/mfg.dll')
  })
  test('a new data folder writes what is waiting to the old one first, then reads the new one', async () => {
    const file: Values = {}
    const { store, commands } = setup({ loadSettings: vi.fn(async () => ({ upscaler: 'fsr' })) }, {}, file)
    store.setValue('upscaler', 'dlss')
    await store.setPath('dataDir', 'D:/data')
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', { upscaler: 'dlss' })
    expect(commands.loadSettings).toHaveBeenCalledWith('D:/data')
    expect(store.values).toEqual({ upscaler: 'fsr' })
  })
})

describe('a refused edit against a refused saved path (review ruling: only the saved path locks PLAY)', () => {
  test.each(['gameDir', 'leonidaExe', 'dataDir', 'cacheDir'] as const)(
    '%s: a refused edit keeps its message for the row, and locks nothing: the saved path is unchanged',
    async (key) => {
      const checkPath = vi.fn(async () => Promise.reject(new BackendError('check_path', 'Not there')))
      const { store } = setup({ checkPath })
      await store.setPath(key, 'D:/typo')
      expect(store.pathErrors).toEqual({ [key]: 'Not there' })
      expect(store.savedPathErrors).toEqual({})
    },
  )
  test.each(['gameDir', 'leonidaExe', 'dataDir', 'cacheDir'] as const)(
    '%s: a saved path refused at start locks until a good one is saved',
    async (key) => {
      const checkPath = vi.fn(async (_key: string, path: string) =>
        path === 'D:/good' ? undefined : Promise.reject(new BackendError('check_path', 'Gone')),
      )
      const { store } = setup({ checkPath })
      await store.checkSavedPaths()
      expect(store.savedPathErrors).toMatchObject({ [key]: 'Gone' })
      expect(store.pathErrors).toMatchObject({ [key]: 'Gone' })
      await store.setPath(key, 'D:/still-bad')
      expect(store.savedPathErrors).toMatchObject({ [key]: 'Gone' })
      await store.setPath(key, 'D:/good')
      expect(store.savedPathErrors[key]).toBeUndefined()
      expect(store.pathErrors[key]).toBeUndefined()
    },
  )
  test('picking the saved path again after a refused edit clears the edit error', async () => {
    const checkPath = vi.fn(async (_key: string, path: string) =>
      path === 'D:/typo' ? Promise.reject(new BackendError('check_path', 'Not there')) : undefined,
    )
    const { store } = setup({ checkPath })
    await store.setPath('dataDir', 'D:/typo')
    expect(await store.setPath('dataDir', 'C:/data')).toBeNull()
    expect(store.pathErrors).toEqual({})
  })
})

describe('pathErrors', () => {
  test('a refused path keeps the backend message under its key, a later good path clears it', async () => {
    const checkPath = vi.fn(async (_key: string, path: string) =>
      path === 'C:/nowhere' ? Promise.reject(new BackendError('check_path', 'Not a folder')) : undefined,
    )
    const { store } = setup({ checkPath })
    expect(store.pathErrors).toEqual({})
    await store.setPath('gameDir', 'C:/nowhere')
    expect(store.pathErrors).toEqual({ gameDir: 'Not a folder' })
    await store.setPath('gameDir', 'D:/game')
    expect(store.pathErrors).toEqual({})
  })
  test('the custom MFG Unlocker DLL is not a path of the configuration: its refusal is not kept here', async () => {
    const checkPath = vi.fn(async () => Promise.reject(new BackendError('check_path', 'Not a DLL')))
    const { store } = setup({ checkPath })
    await store.setPath('mfgUnlocker', 'D:/x.txt')
    expect(store.pathErrors).toEqual({})
  })
})

describe('checkSavedPaths (legacy refreshReady at start)', () => {
  test('the saved game folder, leonida.exe, data and cache folders are asked about; a refusal keeps its message', async () => {
    const checkPath = vi.fn(async (key: string) =>
      key === 'gameDir' || key === 'cacheDir' ? Promise.reject(new BackendError('check_path', `No ${key}`)) : undefined,
    )
    const { store, commands } = setup({ checkPath })
    await store.checkSavedPaths()
    expect(checkPath.mock.calls).toEqual([
      ['gameDir', 'C:/game'],
      ['leonidaExe', 'C:/game/leonida.exe'],
      ['dataDir', 'C:/data'],
      ['cacheDir', 'C:/cache'],
    ])
    expect(store.pathErrors).toEqual({ gameDir: 'No gameDir', cacheDir: 'No cacheDir' })
    expect(store.config.paths.gameDir).toBe('C:/game')
    expect(commands.saveConfig).not.toHaveBeenCalled()
  })
  test('accepted paths leave no error, and an empty path is not asked about', async () => {
    const empty = structuredClone(config)
    empty.paths.leonidaExe = ''
    const { store, commands } = setup({}, { config: empty })
    await store.checkSavedPaths()
    expect(commands.checkPath.mock.calls).toEqual([
      ['gameDir', 'C:/game'],
      ['dataDir', 'C:/data'],
      ['cacheDir', 'C:/cache'],
    ])
    expect(store.pathErrors).toEqual({})
  })
  test('a path changed while it was being checked keeps the newer answer', async () => {
    const slow = deferred()
    const checkPath = vi.fn(async (key: string, path: string) =>
      key === 'gameDir' && path === 'C:/game' ? slow.promise : undefined,
    )
    const { store } = setup({ checkPath })
    const checking = store.checkSavedPaths()
    expect(await store.setPath('gameDir', 'D:/game')).toBeNull()
    slow.reject(new BackendError('check_path', 'Select the folder'))
    await checking
    expect(store.pathErrors).toEqual({})
    expect(store.config.paths.gameDir).toBe('D:/game')
  })
})

describe('setValue', () => {
  test('two changes within 300 ms make one save of both', async () => {
    const { store, commands } = setup()
    store.setValue('upscaler', 'dlss')
    await vi.advanceTimersByTimeAsync(200)
    store.setValue('first_person', 'on')
    await vi.advanceTimersByTimeAsync(200)
    expect(commands.saveSettings).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(100)
    expect(commands.saveSettings).toHaveBeenCalledTimes(1)
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', { upscaler: 'dlss', first_person: 'on' })
  })
  test('the new value shows at once, and "default" removes the key', async () => {
    const { store } = setup({}, {}, { upscaler: 'dlss' })
    await store.loadValues()
    store.setValue('upscaler', 'default')
    expect(store.values).toEqual({})
    store.setValue('first_person', 'on')
    expect(store.values).toEqual({ first_person: 'on' })
    await vi.advanceTimersByTimeAsync(300)
    await store.flush()
    expect(store.values).toEqual({ first_person: 'on' })
  })
  test('saves never overlap', async () => {
    const gate = deferred()
    let inFlight = 0
    let max = 0
    const saveSettings = vi.fn(async (_d: string, changes: Values) => {
      inFlight++
      max = Math.max(max, inFlight)
      if (saveSettings.mock.calls.length === 1) await gate.promise
      inFlight--
      return { ...changes }
    })
    const { store } = setup({ saveSettings })
    store.setValue('a', '1')
    await vi.advanceTimersByTimeAsync(300)
    store.setValue('b', '2')
    await vi.advanceTimersByTimeAsync(300)
    expect(saveSettings).toHaveBeenCalledTimes(1)
    gate.resolve()
    await store.flush()
    expect(saveSettings).toHaveBeenCalledTimes(2)
    expect(max).toBe(1)
  })
  test('a failed save sets the error and reads the file again', async () => {
    const saveSettings = vi.fn(async () => Promise.reject(new BackendError('save_settings', 'Read-only')))
    const loadSettings = vi.fn(async () => ({ upscaler: 'off' }))
    const { store } = setup({ saveSettings, loadSettings })
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(store.error).toBe('Read-only')
    expect(store.values).toEqual({ upscaler: 'off' })
  })
  test('without a data folder the change is dropped with an error', async () => {
    const b = boot()
    b.config.paths.dataDir = ''
    const { commands } = setup()
    const store = new SettingsStore({ commands: commands as never }, b)
    store.setValue('upscaler', 'dlss')
    await store.flush()
    expect(commands.saveSettings).not.toHaveBeenCalled()
    expect(store.error).not.toBeNull()
  })
})

describe('flush', () => {
  test('resolves only after the pending writes', async () => {
    const gate = deferred<Values>()
    const { store } = setup({ saveSettings: vi.fn(() => gate.promise) })
    store.setValue('upscaler', 'dlss')
    let done = false
    const flushed = store.flush().then(() => {
      done = true
    })
    await vi.advanceTimersByTimeAsync(0)
    expect(done).toBe(false)
    gate.resolve({ upscaler: 'dlss' })
    await flushed
    expect(done).toBe(true)
  })
  test('waits for a config save too, and resolves at once when nothing is pending', async () => {
    const gate = deferred()
    const { store } = setup({ saveConfig: vi.fn(() => gate.promise) })
    await store.flush()
    store.setLaunch('dlssPreset', 'K')
    let done = false
    void store.flush().then(() => (done = true))
    await vi.advanceTimersByTimeAsync(0)
    expect(done).toBe(false)
    gate.resolve()
    await vi.advanceTimersByTimeAsync(0)
    expect(done).toBe(true)
  })
})

describe('flush and setPath', () => {
  test('waits for a path still being checked: what is saved before a start has the new path', async () => {
    const check = deferred()
    const { store, commands } = setup({ checkPath: vi.fn(() => check.promise) })
    const setting = store.setPath('gameDir', 'D:/game')
    let done = false
    const flushed = store.flush().then(() => (done = true))
    await vi.advanceTimersByTimeAsync(0)
    expect(done).toBe(false)
    check.resolve()
    await flushed
    expect(await setting).toBeNull()
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
    expect(commands.saveConfig.mock.calls[0]?.[0].paths.gameDir).toBe('D:/game')
  })
  test('a path refused while flush waits lets it resolve, with nothing saved', async () => {
    const check = deferred()
    const { store, commands } = setup({ checkPath: vi.fn(() => check.promise) })
    const setting = store.setPath('gameDir', 'C:/nowhere')
    const flushed = store.flush()
    check.reject(new BackendError('check_path', 'Not a folder'))
    await flushed
    expect(await setting).toBe('Not a folder')
    expect(commands.saveConfig).not.toHaveBeenCalled()
  })
})

describe('setTheme', () => {
  test('stores the preset the beta launcher accepts and clears the colours an older editor saved', async () => {
    // The game gets the preset and these colours (LEONIDA_OVERLAY_THEME): colours kept from the old palette editor
    // would stay in F1 and F3 over the theme picked here, and nothing here can clear them.
    const { store, commands } = setup()
    store.setTheme('ocean')
    await store.flush()
    const saved = commands.saveConfig.mock.calls[0]![0] as Config
    expect(saved.theme.preset).toBe('obsidian')
    expect(saved.theme.colors).toEqual({})
    expect(store.config.theme.colors).toEqual({})
    expect(store.theme).toBe('ocean')
  })
})

describe('setLanguage', () => {
  test('saves the language and shows it at once', async () => {
    const { store, commands } = setup()
    store.setLanguage('fr')
    await store.flush()
    expect((commands.saveConfig.mock.calls[0]![0] as Config).language).toBe('fr')
    expect(i18n.lang).toBe('fr')
    expect(store.config.language).toBe('fr')
  })
  test('"" follows the system language', async () => {
    vi.spyOn(navigator, 'languages', 'get').mockReturnValue(['de-AT', 'en'])
    const { store, commands } = setup()
    store.setLanguage('')
    await store.flush()
    expect((commands.saveConfig.mock.calls[0]![0] as Config).language).toBe('')
    expect(i18n.lang).toBe('de')
  })
})

describe('modifiedCount', () => {
  test('counts launch options and settings of the tab against the defaults', async () => {
    const { store } = setup()
    expect(store.modifiedCount('image')).toBe(0)
    store.setLaunch('console', 'series-x')
    store.setValue('motion_blur', 'off')
    expect(store.modifiedCount('image')).toBe(2)
    expect(store.modifiedCount('display')).toBe(0)
    await vi.advanceTimersByTimeAsync(300)
    await store.flush()
  })
  test('the Advanced tab counts the definitions no row shows', async () => {
    const { store } = setup()
    store.setValue('first_person', 'on')
    store.setValue('texture_quality', 'high')
    expect(store.modifiedCount('advanced')).toBe(2)
    await vi.advanceTimersByTimeAsync(300)
    await store.flush()
  })
})

describe('resetTab', () => {
  test('puts the settings and launch options of the tab back to their defaults, one save of each (only what was changed)', async () => {
    const { store, commands } = setup({}, {}, { frame_rate: '60', motion_blur: 'off', upscaler: 'dlss' })
    await store.loadValues()
    store.setLaunch('console', 'series-x')
    await store.flush()
    commands.saveConfig.mockClear()
    await store.resetTab('image')
    expect(store.config.launch.console).toBe('series-s')
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', { upscaler: 'default', motion_blur: 'default' })
    // another tab's value stays
    expect(store.values).toEqual({ frame_rate: '60' })
  })
  test('the Advanced tab also resets the definitions no row shows', async () => {
    const { store, commands } = setup(
      {},
      {},
      { first_person: 'on', texture_quality: 'high', taa: '1', upscaler: 'dlss' },
    )
    await store.loadValues()
    await store.resetTab('advanced')
    expect(commands.saveSettings).toHaveBeenCalledTimes(1)
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', {
      first_person: 'default',
      texture_quality: 'default',
      taa: 'default',
    })
    expect(store.values).toEqual({ upscaler: 'dlss' })
  })
  test('paths, language and theme are not reset by the Game & Paths tab, the option kept in the F1 file is', async () => {
    const { store, commands } = setup({}, {}, { 'menu_style.skip_intro': '1' })
    await store.loadValues()
    store.setLanguage('fr')
    store.setTheme('mono')
    await store.flush()
    commands.saveConfig.mockClear()
    await store.resetTab('paths')
    expect(commands.saveSettings).toHaveBeenCalledWith(expect.anything(), { 'menu_style.skip_intro': 'default' })
    expect(commands.saveConfig).not.toHaveBeenCalled()
    expect(store.config.language).toBe('fr')
    expect(store.config.theme.preset).toBe('zinc')
    expect(store.config.paths.gameDir).toBe('C:/game')
  })
})

describe('resetAll', () => {
  const start = async () => {
    // (One no row shows, which the Advanced tab lists because the game has it.)
    const { definitions } = boot()
    const { store, commands } = setup(
      {},
      { definitions: [...definitions, { ...definitions[1]!, key: 'full_reflections' }] },
      { frame_rate: '60', upscaler: 'dlss', texture_quality: 'high', 'menu_style.skip_intro': '1' },
    )
    await store.loadValues()
    store.setLaunch('console', 'series-x')
    store.setLanguage('fr')
    await store.flush()
    commands.saveConfig.mockClear()
    commands.saveSettings.mockClear()
    return { store, commands }
  }

  test('puts every tab back to its defaults in one save of each; paths and language stay', async () => {
    const { store, commands } = await start()
    expect(store.canUndoReset).toBe(false)
    await store.resetAll()
    expect(store.values).toEqual({})
    expect(store.config.launch).toEqual(store.defaultLaunch)
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
    expect(commands.saveSettings).toHaveBeenCalledTimes(1)
    expect(store.config.language).toBe('fr')
    expect(store.config.paths.gameDir).toBe('C:/game')
    expect(store.canUndoReset).toBe(true)
  })

  test('its undo brings everything back, once', async () => {
    const { store } = await start()
    const [values, launch] = [store.values, { ...store.config.launch }]
    await store.resetAll()
    await store.undoReset()
    expect(store.values).toEqual(values)
    expect(store.config.launch).toEqual(launch)
    expect(store.canUndoReset).toBe(false)
  })

  test('its undo leaves what was changed since', async () => {
    const { store } = await start()
    await store.resetAll()
    store.setValue('frame_rate', '30')
    await store.undoReset()
    expect(store.values).toMatchObject({ frame_rate: '30', upscaler: 'dlss', texture_quality: 'high' })
    expect(store.config.launch.console).toBe('series-x')
  })

  test('PS5 Pro goes with all it set, and the undo brings it back whole', async () => {
    const { store } = await start()
    store.setGraphicsPreset('ps5-pro')
    await store.flush()
    const [values, replaced] = [store.values, store.config.ps5ProReplaced]
    await store.resetAll()
    expect(store.values).toEqual({})
    expect(store.config.ps5ProReplaced).toBeNull()
    await store.undoReset()
    expect(store.values).toEqual(values)
    expect(store.config.ps5ProReplaced).toEqual(replaced)
  })
})

describe('applyMfgDefault', () => {
  const hardware = (gpu: string) => ({ gpu, vramBytes: null, logicalCores: 8, os: 'Windows' })

  test('turns the MFG Unlocker on once for an RTX 20/30, writes only the DLSS generator, and saves it', async () => {
    const { store, commands } = setup()
    await store.loadValues()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(store.values).toEqual({ frame_generator: 'dlss' })
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', { frame_generator: 'dlss' })
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
    store.setLaunch('useMfgUnlocker', false)
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(false)
  })
  test('keeps a generator already in the file, and never touches frame generation', async () => {
    const { store, commands } = setup({}, {}, { frame_generation: '3x', frame_generator: 'fsr' })
    await store.loadValues()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(store.values).toEqual({ frame_generation: '3x', frame_generator: 'fsr' })
    expect(commands.saveSettings).not.toHaveBeenCalled()
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
  })
  test('writes nothing when the file already names DLSS', async () => {
    const { store, commands } = setup({}, {}, { frame_generation: '2x', frame_generator: 'dlss' })
    await store.loadValues()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(store.values).toEqual({ frame_generation: '2x', frame_generator: 'dlss' })
    expect(commands.saveSettings).not.toHaveBeenCalled()
  })
  test('waits for the first settings read before it writes the DLSS generator', async () => {
    const reading = deferred<Values>()
    const { store, commands } = setup({ loadSettings: () => reading.promise })
    void store.loadValues()
    const applying = store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await Promise.resolve()
    expect(commands.saveSettings).not.toHaveBeenCalled()
    reading.resolve({})
    await applying
    await store.flush()
    expect(store.values).toEqual({ frame_generator: 'dlss' })
    expect(commands.saveSettings).toHaveBeenCalledWith('C:/data', { frame_generator: 'dlss' })
  })
  test('waits for a second read that began meanwhile, and keeps the generator that one finds', async () => {
    const reads = [deferred<Values>(), deferred<Values>()]
    let asked = 0
    const { store, commands } = setup({ loadSettings: () => reads[asked++]!.promise })
    void store.loadValues()
    const applying = store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    void store.loadValues()
    reads[0]!.resolve({ frame_generation: '3x', frame_generator: 'fsr' })
    await Promise.resolve()
    reads[1]!.resolve({ frame_generation: '3x', frame_generator: 'fsr' })
    await applying
    await store.flush()
    expect(store.values).toEqual({ frame_generation: '3x', frame_generator: 'fsr' })
    expect(commands.saveSettings).not.toHaveBeenCalled()
  })
  test('writes no generator over a file that could not be read', async () => {
    const { store, commands } = setup({ loadSettings: () => Promise.reject(new Error('os error 32')) })
    await store.loadValues()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 3090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(commands.saveSettings).not.toHaveBeenCalled()
  })
  test('turns the option off on another card but leaves the game settings alone', async () => {
    const build = boot()
    build.config.launch.useMfgUnlocker = true
    const { store, commands } = setup({}, { config: build.config }, { frame_generation: '2x', frame_generator: 'dlss' })
    await store.loadValues()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 4090'))
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(false)
    expect(store.values).toEqual({ frame_generation: '2x', frame_generator: 'dlss' })
    expect(commands.saveSettings).not.toHaveBeenCalled()
    expect(commands.saveConfig).toHaveBeenCalledTimes(1)
  })
  test('leaves it off on another card without a save', async () => {
    const { store, commands } = setup()
    await store.applyMfgDefault(hardware('NVIDIA GeForce RTX 4090'))
    await store.flush()
    expect(commands.saveConfig).not.toHaveBeenCalled()
    expect(commands.saveSettings).not.toHaveBeenCalled()
  })
})

describe('setMfgUnlocker', () => {
  test('on: the option, the DLSS generator and 2x frame generation, all through the store', async () => {
    const { store } = setup()
    const setLaunch = vi.spyOn(store, 'setLaunch')
    const setValue = vi.spyOn(store, 'setValue')
    store.setMfgUnlocker(true)
    expect(setLaunch.mock.calls).toEqual([['useMfgUnlocker', true]])
    expect(setValue.mock.calls).toEqual([
      ['frame_generator', 'dlss'],
      ['frame_generation', '2x'],
    ])
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(store.values).toMatchObject({ frame_generator: 'dlss', frame_generation: '2x' })
  })
  test('on with 3x and FSR: DLSS replaces FSR and 3x stays', () => {
    const { store } = setup({}, {}, { frame_generation: '3x', frame_generator: 'fsr' })
    return store.loadValues().then(() => {
      const setValue = vi.spyOn(store, 'setValue')
      store.setMfgUnlocker(true)
      expect(setValue.mock.calls).toEqual([['frame_generator', 'dlss']])
    })
  })
  test('off with DLSS frame generation on: the option and frame generation go off, through the store', async () => {
    const { store } = setup({}, {}, { frame_generation: '3x', frame_generator: 'dlss' })
    await store.loadValues()
    store.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(store, 'setValue')
    store.setMfgUnlocker(false)
    expect(setValue.mock.calls).toEqual([['frame_generation', 'off']])
    expect(store.config.launch.useMfgUnlocker).toBe(false)
    expect(store.values).toMatchObject({ frame_generation: 'off', frame_generator: 'dlss' })
  })
  test('off with the generator at default: the card decides (NVIDIA yes, AMD no)', async () => {
    const hardware = (gpu: string) => ({ gpu, vramBytes: null, logicalCores: 8, os: 'Windows' })
    const { store } = setup({}, {}, { frame_generation: '2x' })
    await store.loadValues()
    store.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(store, 'setValue')
    store.setMfgUnlocker(false, hardware('AMD Radeon RX 7900 XTX'))
    expect(setValue).not.toHaveBeenCalled()
    store.setMfgUnlocker(false, hardware('NVIDIA GeForce RTX 3090'))
    expect(setValue.mock.calls).toEqual([['frame_generation', 'off']])
  })
  test('off with FSR frame generation: nothing else changes', async () => {
    const { store } = setup({}, {}, { frame_generation: '2x', frame_generator: 'fsr' })
    await store.loadValues()
    store.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(store, 'setValue')
    store.setMfgUnlocker(false)
    expect(setValue).not.toHaveBeenCalled()
    expect(store.config.launch.useMfgUnlocker).toBe(false)
  })
})

describe('setMfgUnlocker and the F1 menu file', () => {
  test('off while the F1 menu has it on: the F1 line goes, the switch then shows off', async () => {
    const { store, commands } = setup({}, {}, { 'menu_style.mfg_unlocker': '1' })
    await store.loadValues()
    const setValue = vi.spyOn(store, 'setValue')
    store.setMfgUnlocker(false)
    expect(setValue.mock.calls).toEqual([['menu_style.mfg_unlocker', 'default']])
    expect(store.values['menu_style.mfg_unlocker']).toBeUndefined()
    await store.flush()
    expect(commands.saveSettings).toHaveBeenCalledWith(expect.anything(), { 'menu_style.mfg_unlocker': 'default' })
  })
})

describe('setMfgUnlocker when settings.ini refuses its part', () => {
  const refused = () => vi.fn(async () => Promise.reject(new BackendError('save_settings', 'Read-only')))
  const lastSaved = (commands: ReturnType<typeof setup>['commands']) =>
    (commands.saveConfig.mock.calls.at(-1)?.[0] as Config | undefined)?.launch.useMfgUnlocker

  test('on: the option goes back off, saved so, and the error says why; a start waits for it', async () => {
    const { store, commands } = setup({ saveSettings: refused() })
    store.setMfgUnlocker(true)
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(false)
    expect(lastSaved(commands)).toBe(false)
    expect(store.error).toBe('Read-only')
  })

  test('off: the option goes back on (DLSS frame generation is still on in the file)', async () => {
    const file: Values = { frame_generation: '3x', frame_generator: 'dlss' }
    const { store, commands } = setup({ saveSettings: refused() }, {}, file)
    await store.loadValues()
    store.setLaunch('useMfgUnlocker', true)
    await store.flush()
    store.setMfgUnlocker(false)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(lastSaved(commands)).toBe(true)
    expect(store.values).toMatchObject({ frame_generation: '3x' })
  })

  test('a write that works keeps the option', async () => {
    const { store, commands } = setup()
    store.setMfgUnlocker(true)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(lastSaved(commands)).toBe(true)
    expect(store.error).toBeNull()
  })

  test('on, then off before the first answer, both refused: the option is back to what it was before the first switch', async () => {
    const { store, commands } = setup({ saveSettings: refused() })
    store.setMfgUnlocker(true)
    store.setMfgUnlocker(false)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(false)
    expect(lastSaved(commands)).toBe(false)
  })

  test('off, then on before the first answer, both refused: the option is back on', async () => {
    const file: Values = { frame_generation: '3x', frame_generator: 'dlss' }
    const { store, commands } = setup({ saveSettings: refused() }, {}, file)
    await store.loadValues()
    store.setLaunch('useMfgUnlocker', true)
    await store.flush()
    store.setMfgUnlocker(false)
    store.setMfgUnlocker(true)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(lastSaved(commands)).toBe(true)
  })

  test('on written, then off refused: the option goes back to on, the value the file now agrees with', async () => {
    const file: Values = {}
    const saveSettings = vi.fn(async (_dir: string, changes: Values): Promise<Values> => {
      if (saveSettings.mock.calls.length > 1) throw new BackendError('save_settings', 'Read-only')
      Object.assign(file, changes)
      return { ...file }
    })
    const { store, commands } = setup({ saveSettings }, {}, file)
    store.setMfgUnlocker(true)
    store.setMfgUnlocker(false)
    await store.flush()
    expect(store.config.launch.useMfgUnlocker).toBe(true)
    expect(lastSaved(commands)).toBe(true)
  })
})

describe('the game found on the drives after the window opened', () => {
  const unknown = { ...config, paths: { ...config.paths, gameDir: '', leonidaExe: '' } }
  const FOUND = { ...unknown.paths, gameDir: 'D:\\Games\\TheGame', leonidaExe: 'D:\\Games\\TheGame\\bin\\leonida.exe' }

  function searching(saved = unknown) {
    const answer = deferred<typeof FOUND | null>()
    const findGame = vi.fn(() => answer.promise)
    return { ...setup({ findGame }, { config: saved }), answer, findGame }
  }

  test('its folder and its leonida.exe are taken and saved', async () => {
    const { store, commands, answer, findGame } = searching()
    const done = store.findGame()
    expect(store.findingGame).toBe(true)
    // One search at a time.
    expect(await store.findGame()).toBe(false)
    expect(findGame).toHaveBeenCalledTimes(1)
    answer.resolve(FOUND)
    expect(await done).toBe(false)
    expect(store.findingGame).toBe(false)
    expect(store.config.paths).toEqual(FOUND)
    expect(commands.saveConfig.mock.lastCall?.[0].paths).toEqual(FOUND)
  })

  test('a folder the player chose meanwhile stays, and so does another path they changed', async () => {
    const chosen = searching()
    const done = chosen.store.findGame()
    await chosen.store.setPath('gameDir', 'E:\\Mine')
    chosen.answer.resolve(FOUND)
    expect(await done).toBe(false)
    expect(chosen.store.config.paths).toEqual({ ...unknown.paths, gameDir: 'E:\\Mine' })

    const other = searching()
    const late = other.store.findGame()
    await other.store.setPath('leonidaExe', 'E:\\Mandy\\leonida.exe')
    await other.store.setPath('dataDir', 'E:\\Saves')
    other.answer.resolve(FOUND)
    await late
    expect(other.store.config.paths).toEqual({
      ...FOUND,
      leonidaExe: 'E:\\Mandy\\leonida.exe',
      dataDir: 'E:\\Saves',
    })
  })

  test('nothing is taken while a game runs, nothing found or a failed search', async () => {
    const running = searching()
    const done = running.store.findGame(() => true)
    running.answer.resolve(FOUND)
    expect(await done).toBe(false)
    expect(running.store.config.paths).toEqual(unknown.paths)

    const none = searching()
    const empty = none.store.findGame()
    none.answer.resolve(null)
    expect(await empty).toBe(false)

    const failing = searching()
    const failed = failing.store.findGame()
    failing.answer.reject(new Error('no'))
    await expect(failed).rejects.toThrow('no')
    expect(failing.store.findingGame).toBe(false)
  })

  test('the whole game in the place of an incomplete folder says so', async () => {
    const { store, answer } = searching({ ...config, paths: { ...config.paths, gameDir: 'C:\\Downloads' } })
    const done = store.findGame()
    answer.resolve({ ...config.paths, gameDir: FOUND.gameDir })
    expect(await done).toBe(true)
    expect(store.config.paths.gameDir).toBe(FOUND.gameDir)
  })
})
