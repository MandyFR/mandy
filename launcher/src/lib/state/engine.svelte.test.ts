import { describe, expect, test, vi } from 'vitest'
import type { Config, Definition, Hardware, LaunchOptions } from '../backend/types'
import type { LayoutRow } from '../settings/layout'
import { EngineStore } from './engine.svelte'
import { testConfig } from './fixtures/testConfig'
import { nativeSaid } from './nativeSaid'
import { nativeHold, nativeLack } from './settingsView'

const known = { there: true, made: 0, copies: 'C:\\Data\\7952987A\\saves-before-native' }

const rtx = {
  gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
  vramBytes: 8188 * 1024 ** 2,
  logicalCores: 16,
  os: 'Windows 11',
}

function store(engine = 'usual', made = 0) {
  const config: Config = testConfig()
  config.launch.engine = engine
  const setLaunch = vi.fn((key: keyof LaunchOptions, value: unknown) => {
    Object.assign(config.launch, { [key]: value })
  })
  const nativeEngine = vi.fn(async () => ({ ...known, made }))
  const settings = { config, setLaunch, flush: async () => {} }
  return {
    engine: new EngineStore({ commands: { nativeEngine, clearShaderCache: async () => 0 }, settings }),
    setLaunch,
  }
}

describe('the engine PLAY starts', () => {
  test('is the usual one, and the choice is not shown where the other one is not there', async () => {
    const { engine } = store()
    expect([engine.native, engine.offered]).toEqual([false, false])
    await engine.refresh()
    expect([engine.native, engine.offered, engine.copies]).toEqual([false, true, known.copies])
  })

  test('is the native one only after the box said yes; the way back asks nothing', () => {
    const { engine, setLaunch } = store()
    engine.choose('native')
    expect([engine.asking, engine.native]).toEqual([true, false])
    engine.answer(false)
    expect([engine.asking, engine.native]).toEqual([false, false])
    expect(setLaunch).not.toHaveBeenCalled()
    engine.choose('native')
    engine.answer(true)
    expect([engine.asking, engine.native]).toEqual([false, true])
    // Chosen already: nothing to ask.
    engine.choose('native')
    expect(engine.asking).toBe(false)
    engine.choose('usual')
    expect(engine.native).toBe(false)
    expect(setLaunch.mock.calls).toEqual([
      ['engineChosen', true],
      ['engine', 'native'],
      ['engine', 'usual'],
    ])
  })

  test('on a Mac it is the native one, and there is nothing to choose', async () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)')
    const { engine } = store('native')
    await engine.refresh()
    expect([engine.native, engine.offered]).toEqual([true, false])
    agent.mockRestore()
  })

  test('is picked for the card until the player chooses', async () => {
    const { engine } = store()
    // Not before its programs were found.
    engine.settle(rtx)
    expect(engine.native).toBe(false)
    await engine.refresh()
    engine.settle({ ...rtx, gpu: 'Intel(R) Arc(TM) B580 Graphics' })
    expect(engine.native).toBe(false)
    engine.settle(rtx)
    expect([engine.native, engine.picked, engine.asking]).toEqual([true, true, false])
    engine.choose('usual')
    engine.settle(rtx)
    expect([engine.native, engine.picked]).toEqual([false, false])
  })

  test('is left as it was where the native one was played before', async () => {
    for (const before of ['usual', 'native']) {
      const { engine, setLaunch } = store(before, 5)
      await engine.refresh()
      engine.settle(rtx)
      expect([engine.native, engine.picked]).toEqual([before === 'native', false])
      expect(setLaunch.mock.calls).toEqual([['engineChosen', true]])
    }
  })

  test('chosen while its programs are gone, it is still shown: the way back is there', () => {
    expect(store('native').engine.offered).toBe(true)
  })
})

test('the reasons known are said in words, any other as it came', () => {
  const said = [
    'getting ready takes 11 GB on the disk of C:\\Mandy\\cache\\native\\program, and 6 are free',
    'this is another version of the game than this engine is for (BLAKE3 ab)',
    'C:\\Mandy\\native\\leonida-native.exe is not there',
    'the game is running already',
    'the saves could not be copied first, and without that this engine does not touch them: Access is denied. (os error 5)',
    'Sample card does not have mesh shaders, enhanced barriers',
    'its program ended with 0xc0000005',
  ].map(nativeSaid)
  expect(said).toEqual([
    'Its first start asks for 11 GB on drive C:, and 6 GB are free.',
    'The native engine only knows version 1.0.2.1 of the game.',
    'One of its files is gone, often to an antivirus’ quarantine. Installing Mandy’s update again puts it back.',
    'The game is running already.',
    'Your saves could not be copied first, and without a copy it does not start. Access is denied. (os error 5)',
    'The card Sample card does not have what it needs: mesh shaders, enhanced barriers.',
    'It said: its program ended with 0xc0000005.',
  ])
})

test('a row says when the native engine has nothing for it, or not for the choice made', () => {
  const definition = (native: string[] | null): Definition => ({
    key: 'upscaler',
    label: '',
    description: '',
    choices: ['off', 'dlss', 'dittosr'],
    defaultDetail: null,
    advanced: false,
    launchOnly: false,
    native,
  })
  const setting: LayoutRow = {
    id: 'upscaler',
    source: { kind: 'setting', key: 'upscaler' },
    control: 'segmented',
    label: 'setting.upscaler.label',
  }
  const launch = (key: keyof LaunchOptions): LayoutRow => ({ ...setting, id: key, source: { kind: 'launch', key } })
  const known = definition(['off', 'dlss'])
  expect(['default', 'dlss', false, 'dittosr'].map((value) => nativeLack(setting, value, known))).toEqual([
    null,
    null,
    null,
    'native.row.choice',
  ])
  expect(nativeLack(setting, 'dlss', definition(null))).toBe('native.row.none')
  expect(nativeLack(launch('useMfgUnlocker'), true, undefined)).toBeNull()
  expect(nativeLack(launch('gameDisplay'), 'primary', undefined)).toBeNull()
  expect(nativeLack(launch('console'), 'ps5-pro', undefined)).toBe('native.row.ps5_pro')
  expect(nativeLack(launch('console'), 'series-x', undefined)).toBeNull()
})

describe('the sun’s ray-traced shadows on a Radeon RX 6000 with the native engine', () => {
  const sun = { id: 'rt_directional_shadows', source: { kind: 'setting', key: 'rt_directional_shadows' } } as LayoutRow
  const card = (gpu: string, platform = 'windows') => ({ ...rtx, gpu, platform }) as Hardware

  test('says that they stay at Low where more is chosen', () => {
    for (const gpu of ['AMD Radeon RX 6800', 'AMD Radeon RX 6800M', 'AMD Radeon RX 6750 XT', 'AMD Radeon RX 6900 XT']) {
      for (const value of ['medium', 'high', 'ultra']) {
        expect(nativeHold(sun, value, card(gpu), ''), `${gpu} ${value}`).toBe('native.row.sun_low')
      }
      for (const value of ['low', 'default']) expect(nativeHold(sun, value, card(gpu), '')).toBeNull()
    }
  })

  test('says nothing on another card, of another setting, under Linux, or where the player let it through', () => {
    for (const gpu of [
      'AMD Radeon RX 7800 XT',
      'AMD Radeon RX 9070 XT',
      'AMD Radeon RX 5700 XT',
      'NVIDIA GeForce RTX 3090',
      'Intel Arc A750',
      '',
    ]) {
      expect(nativeHold(sun, 'high', card(gpu), ''), gpu).toBeNull()
    }
    expect(nativeHold(sun, 'high', null, '')).toBeNull()
    const rx6800 = card('AMD Radeon RX 6800')
    expect(
      nativeHold({ ...sun, source: { kind: 'setting', key: 'rt_local_shadows' } } as LayoutRow, 'high', rx6800, ''),
    ).toBeNull()
    expect(nativeHold(sun, 'high', card('AMD Radeon RX 6800', 'linux'), '')).toBeNull()
    expect(nativeHold(sun, 'high', rx6800, 'LEONIDA_NATIVE_SUN_STAYS_LOW=0')).toBeNull()
    expect(nativeHold(sun, 'high', rx6800, 'LEONIDA_NATIVE_SUN_STAYS_LOW=1')).toBe('native.row.sun_low')
  })
})
