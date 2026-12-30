import { expect, test } from 'vitest'
import type { Config, Hardware, Values } from '../backend/types'
import { testBackend } from './fixtures/testBackend'
import {
  advisedLabel,
  applyRecommended,
  recommendedMisses,
  recommendedProfile,
  recommendedSetup,
  rowAdvice,
} from './recommended'
import { SettingsStore } from './settings.svelte'

const RTX_12: Hardware = {
  gpu: 'NVIDIA GeForce RTX 4070',
  vendor: 0x10de,
  vramBytes: 11.99 * 2 ** 30,
  logicalCores: 16,
  os: 'Windows 11',
} as Hardware

/** A launcher whose settings.ini and config are kept from one start to the next. */
function launcher(values: Values) {
  let file = { ...values }
  let config: Config | null = null
  const { backend } = testBackend({
    commands: {
      loadSettings: () => Promise.resolve({ ...file }),
      saveSettings: (_dir: string, changes: Values) => {
        file = Object.fromEntries(Object.entries({ ...file, ...changes }).filter(([, value]) => value !== 'default'))
        return Promise.resolve({ ...file })
      },
      saveConfig: (next: Config) => {
        config = structuredClone(next)
        return Promise.resolve()
      },
    } as never,
  })
  return async (): Promise<SettingsStore> => {
    const boot = await backend.commands.bootstrap()
    const choices = 'off on boost 2x 3x dlss fsr performance balanced quality'.split(' ')
    const definitions = ['upscaler', 'upscaler_mode', 'frame_generation', 'frame_generator', 'reflex'].map((key) => ({
      ...boot.definitions[0]!,
      key,
      choices: [...choices, 'ultra performance'],
      defaultDetail: null,
    }))
    const settings = new SettingsStore(
      { commands: backend.commands },
      { ...boot, config: config ?? boot.config, definitions },
    )
    await settings.loadValues()
    return settings
  }
}

const all = (settings: SettingsStore) => ({ ...settings.values, console: settings.config.launch.console })

test('on a Mac the advice goes by the chip, and has nothing of NVIDIA’s or AMD’s', async () => {
  const mac = (gpu: string): Hardware =>
    ({ gpu, vendor: null, vramBytes: null, logicalCores: 16, os: 'macOS' }) as Hardware
  expect(
    ['Apple M4 Max', 'Apple M3 Ultra', 'Apple M4 Pro', 'Apple M2'].map((gpu) => recommendedProfile(mac(gpu))),
  ).toEqual(['balanced', 'balanced', 'performance', 'performance'])
  const reco = recommendedSetup(mac('Apple M4 Max'))
  // The sizes were measured beside each other: the one of the Mac's own screen fills it, and is the faster one.
  expect(reco?.resolution).toEqual({ over: '2560x1440', value: '2304x1440' })
  expect(recommendedSetup(mac('Apple M2'))?.resolution?.value).toBe('1728x1080')
  expect(Object.fromEntries(reco!.advised.map(({ key, value }) => [key, value]))).toEqual({
    console: 'series-x',
    upscaler: 'dlss',
    upscaler_mode: 'performance',
    frame_generation: '2x',
    frame_generator: 'fsr',
  })
  // What a first start on a Mac begins with is as advised, but for the console (tools/macos/mandy.sh).
  const settings = await launcher({ upscaler: 'dlss', upscaler_mode: 'performance', frame_generation: '2x' })()
  settings.setLaunch('console', 'series-x')
  expect(recommendedMisses(reco, settings.config, settings.values)).toEqual({})
})

const GIB = 2 ** 30

/** A Mac by its chip and memory. */
const macWith = (gpu: string, gib: number): Hardware =>
  ({ gpu, vendor: null, vramBytes: null, memoryBytes: gib * GIB, logicalCores: 8, os: 'macOS' }) as Hardware

test('a Mac with 16 or 18 GB is advised a game that fits: no ray tracing, and a picture no larger than 1080 lines', async () => {
  const advised = (gpu: string, gib: number) =>
    Object.fromEntries(recommendedSetup(macWith(gpu, gib))!.advised.map(({ key, value }) => [key, value]))
  expect(advised('Apple M3', 16)).toMatchObject({ 'menu_style.ray_tracing': '0', resolution: '1728x1080' })
  expect(advised('Apple M3 Pro', 18)).toMatchObject({ 'menu_style.ray_tracing': '0' })
  // An M1 or M2 traces no rays: there is nothing to turn off.
  expect(advised('Apple M1 Pro', 16)).not.toHaveProperty('menu_style.ray_tracing')
  expect(advised('Apple M1 Pro', 16)).toHaveProperty('resolution')
  for (const [gpu, gib] of [
    ['Apple M4', 24],
    ['Apple M4 Max', 36],
    ['Apple M3', 0],
  ] as const) {
    expect(advised(gpu, gib), `${gpu}, ${gib} GB`).not.toHaveProperty('menu_style.ray_tracing')
    expect(advised(gpu, gib), `${gpu}, ${gib} GB`).not.toHaveProperty('resolution')
  }
})

test('on a small Mac a size that is no larger counts as advised, and so does the game’s own choice', async () => {
  const reco = recommendedSetup(macWith('Apple M3', 16))
  const settings = await launcher({})()
  const missed = (size: string) => {
    settings.setLaunch('resolution', size)
    return recommendedMisses(reco, settings.config, settings.values).resolution
  }
  expect(['default', '1280x720', '1728x1080', '1920x1080'].map(missed)).toEqual(Array(4).fill(undefined))
  // The smaller one has the shape of the one that was chosen.
  expect(['2304x1440', '3024x1890'].map(missed)).toEqual(Array(2).fill('1728x1080'))
  expect(['2560x1440', '3840x2160', '3440x1440'].map(missed)).toEqual(Array(3).fill('1920x1080'))
})

test('a small Mac’s advice is set at once, and "Custom" and "Undo" give all of it back', async () => {
  const mac = macWith('Apple M3', 16)
  const settings = await launcher({ upscaler: 'dlss', upscaler_mode: 'quality', resolution: '2304x1440' })()
  const own = all(settings)
  const advice = recommendedSetup(mac)
  await applyRecommended(settings, advice, mac)
  expect(settings.values).toMatchObject({ 'menu_style.ray_tracing': '0', resolution: '1728x1080' })
  expect(settings.config.launch.resolution).toBe('1728x1080')
  expect(recommendedMisses(advice, settings.config, settings.values)).toEqual({})
  settings.restoreOwnSettings()
  expect(all(settings)).toEqual(own)
  expect(settings.config.launch.resolution).toBe('2304x1440')
  await applyRecommended(settings, advice, mac)
  settings.undoChange()
  expect(all(settings)).toEqual(own)
  expect(settings.config.launch.resolution).toBe('2304x1440')
})

test('the rows of ray tracing and of the size say what a small Mac is advised', async () => {
  const reco = recommendedSetup(macWith('Apple M3', 16))
  const settings = await launcher({ resolution: '2304x1440' })()
  const said = (id: string) => rowAdvice(id, reco, settings.config, settings.values)
  expect([said('rayTracing'), said('resolution')]).toEqual(['0', '1728x1080'])
  expect(advisedLabel('rayTracing', '0')).toBe('Off')
  settings.setValue('menu_style.ray_tracing', '0')
  expect(said('rayTracing')).toBeNull()
})

test('"Custom" gives back all that the advice changed, frame generation and Reflex too', async () => {
  const start = launcher({
    upscaler: 'fsr',
    upscaler_mode: 'performance',
    frame_generation: '3x',
    frame_generator: 'fsr',
    reflex: 'boost',
    gamma: '18',
  })
  const settings = await start()
  const own = all(settings)
  const advice = recommendedSetup(RTX_12)
  await applyRecommended(settings, advice, RTX_12)
  expect(settings.values).toMatchObject({ frame_generation: '2x', frame_generator: 'dlss', reflex: 'on', gamma: '18' })
  settings.restoreOwnSettings()
  expect(all(settings)).toEqual(own)

  // "Undo" takes the whole of it back as well.
  await applyRecommended(settings, advice, RTX_12)
  settings.undoChange()
  expect(all(settings)).toEqual(own)
})

test('the mix survives several profiles and a restart, and belongs to its data folder', async () => {
  const start = launcher({ upscaler: 'fsr', upscaler_mode: 'performance', gamma: '18' })
  const first = await start()
  const own = all(first)
  first.applyProfile('quality', RTX_12)
  first.applyProfile('performance', RTX_12)
  await first.flush()

  const next = await start()
  expect(next.profile(RTX_12)).toBe('performance')
  const { dataDir } = next.config.paths
  next.config.paths.dataDir = 'D:/elsewhere'
  expect(next.hasOwnSettings).toBe(false)
  next.restoreOwnSettings()
  expect(next.profile(RTX_12)).toBe('performance')
  next.config.paths.dataDir = dataDir
  next.restoreOwnSettings()
  expect(all(next)).toEqual(own)
  expect(next.profile(RTX_12)).toBeNull()

  // One kept by an older launcher names no folder: it is taken.
  next.applyProfile('quality', RTX_12)
  next.config.ownSettings = { upscaler: 'fsr' }
  expect(next.hasOwnSettings).toBe(true)
})

test('a setting changed by hand under a profile makes a new mix, which replaces the one before', async () => {
  const settings = await launcher({ upscaler: 'fsr', upscaler_mode: 'performance' })()
  settings.applyProfile('quality', RTX_12)
  settings.setValue('upscaler_mode', 'ultra performance')
  settings.applyProfile('balanced', RTX_12)
  settings.restoreOwnSettings()
  expect(settings.values).toMatchObject({ upscaler: 'dlss', upscaler_mode: 'ultra performance' })
})
