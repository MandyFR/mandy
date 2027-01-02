import { beforeEach, describe, expect, test, vi } from 'vitest'
import type { Definition, Hardware, LaunchOptions, Package, Values } from '../backend/types'
import {
  hasDlss,
  advancedCacheDir,
  advancedValue,
  advancedWrongParts,
  applyMfgDefault,
  autoInstallIds,
  dittoMissing,
  dlssFgStackState,
  offeredWithDitto,
  rayReconstructionWanting,
  runtimeNeeded,
  streamlineWanting,
  getFieldDimState,
  isFieldModified,
  isIntelGpu,
  isLaunchModified,
  isNvidiaOrUnknown,
  isRtx20or30,
  isRtx40or50,
  isTitleModified,
  f1Choice,
  mfgUnlockerMenuWrite,
  mfgUnlockerShown,
  mfgUnlockerWrites,
  optionalAndMissing,
  pastTwoTimes,
  xefgTwoTimesOnly,
  xefgWrites,
  type RuleState,
  dlssNrWithFrameGeneration,
  isRtx20to40,
  nativeByDefault,
  isRtx50,
  isRtxCard,
  neuralRenderingOn,
} from './rules'

const defaultLaunch: LaunchOptions = {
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

const def = (key: string, extra: Partial<Definition> = {}): Definition => ({
  key,
  label: key,
  description: '',
  choices: [],
  defaultDetail: null,
  advanced: false,
  launchOnly: false,
  ...extra,
})

function state(
  launch: Partial<LaunchOptions> = {},
  values: Record<string, string> = {},
  definitions: Definition[] = [],
): RuleState {
  return { launch: { ...defaultLaunch, ...launch }, defaultLaunch, values, definitions }
}

const gpu = (name: string | null): Hardware => ({ gpu: name, vramBytes: null, logicalCores: 8, os: 'Windows' })

describe('isTitleModified / isLaunchModified / isFieldModified', () => {
  test('a title setting is modified when it is set to anything but default; absent is default', () => {
    expect(isTitleModified({}, 'upscaler')).toBe(false)
    expect(isTitleModified({ upscaler: 'default' }, 'upscaler')).toBe(false)
    expect(isTitleModified({ upscaler: 'dlss' }, 'upscaler')).toBe(true)
  })
  test('a launch option is modified when it differs from the default launch options', () => {
    expect(isLaunchModified(state().launch, defaultLaunch, 'console')).toBe(false)
    expect(isLaunchModified(state({ console: 'series-x' }).launch, defaultLaunch, 'console')).toBe(true)
    expect(isLaunchModified(state({ streamBudget: 2048 }).launch, defaultLaunch, 'streamBudget')).toBe(true)
  })
  test('resolution is always a launch option', () => {
    const s = state({ resolution: '2560x1440' }, {}, [def('resolution', { launchOnly: true })])
    expect(isFieldModified(s, 'resolution')).toBe(true)
    expect(isFieldModified(state({}, { resolution: 'x' }, [def('resolution')]), 'resolution')).toBe(false)
  })
  test('a key with a definition that is not launch-only is a title setting', () => {
    const s = state({}, { gamma: '12' }, [def('gamma')])
    expect(isFieldModified(s, 'gamma')).toBe(true)
    expect(isFieldModified(state({}, {}, [def('gamma')]), 'gamma')).toBe(false)
  })
  test('a launch-only definition, or no definition, falls to the launch options', () => {
    expect(isFieldModified(state({ dlssPreset: 'K' }), 'dlssPreset')).toBe(true)
    expect(isFieldModified(state({ console: 'series-x' }, {}, [def('console', { launchOnly: true })]), 'console')).toBe(
      true,
    )
  })
})

describe('dlssFgStackState', () => {
  const pkg = (id: string, status: Package['status']): Package => ({
    id,
    title: id,
    detail: '',
    folder: '',
    status,
    missing: [],
    mismatched: [],
  })

  test('not checked while there is no list', () => {
    expect(dlssFgStackState(null)).toEqual({
      checked: false,
      dlssReady: false,
      streamlineReady: false,
      mfgReady: false,
      missingIds: [],
    })
    expect(dlssFgStackState([]).checked).toBe(false)
  })
  test('everything present', () => {
    expect(dlssFgStackState([pkg('dlss', 'Verified'), pkg('streamline', 'Installed'), pkg('mfg', 'Verified')])).toEqual(
      {
        checked: true,
        dlssReady: true,
        streamlineReady: true,
        mfgReady: true,
        missingIds: [],
      },
    )
  })
  test('a missing or absent package is listed, in dlss, streamline, mfg order', () => {
    const result = dlssFgStackState([pkg('dlss', 'Missing'), pkg('mfg', 'Verified'), pkg('other', 'Verified')])
    expect(result.checked).toBe(true)
    expect(result.dlssReady).toBe(false)
    expect(result.streamlineReady).toBe(false)
    expect(result.mfgReady).toBe(true)
    expect(result.missingIds).toEqual(['dlss', 'streamline'])
  })
})

describe('DittoSR, which no package brings', () => {
  const both = [
    ['upscaler', 'dittosr'],
    ['frame_generator', 'ditto'],
  ] as const

  test.each(both)('%s offers it while its file is there, or to who has chosen it', (key, ditto) => {
    expect(offeredWithDitto(key, ditto, 'default', true)).toBe(true)
    for (const found of [false, null]) {
      expect(offeredWithDitto(key, ditto, 'default', found)).toBe(false)
      expect(offeredWithDitto(key, ditto, 'dlss', found)).toBe(false)
      expect(offeredWithDitto(key, ditto, ditto, found)).toBe(true)
      for (const other of ['default', 'dlss', 'fsr']) expect(offeredWithDitto(key, other, 'default', found)).toBe(true)
    }
  })

  test.each(both)('%s says that its file is missing to who has chosen it, once that is known', (key, ditto) => {
    expect(dittoMissing(key, ditto, false)).toMatch(/^settings\.upscaling\.ditto\.no_/)
    expect(dittoMissing(key, ditto, true)).toBeNull()
    expect(dittoMissing(key, ditto, null)).toBeNull()
    expect(dittoMissing(key, 'dlss', false)).toBeNull()
  })

  test('another setting has nothing to do with it', () => {
    expect(offeredWithDitto('upscaler_mode', 'quality', 'default', false)).toBe(true)
    expect(dittoMissing('upscaler_mode', 'dittosr', false)).toBeNull()
  })
})

describe('rayReconstructionWanting', () => {
  const packages = (status: Package['status']): Package[] => [
    { id: 'dlss-rr', title: '', detail: '', folder: 'dlss', status, missing: [], mismatched: [] },
  ]
  const rtx = { gpu: 'NVIDIA GeForce RTX 2070 SUPER' }
  const on = { dlss_rr: 'on' }

  test('on, with DLSS as the upscaler (chosen or by default), on an RTX without its file', () => {
    expect(rayReconstructionWanting(on, rtx, packages('Missing'))).toBe(true)
    expect(rayReconstructionWanting({ ...on, upscaler: 'dlss' }, rtx, packages('Missing'))).toBe(true)
  })

  test('not once the file is there, nor off, nor with another upscaler', () => {
    expect(rayReconstructionWanting(on, rtx, packages('Verified'))).toBe(false)
    expect(rayReconstructionWanting(on, rtx, packages('Installed'))).toBe(false)
    expect(rayReconstructionWanting(on, rtx, [])).toBe(false)
    expect(rayReconstructionWanting({}, rtx, packages('Missing'))).toBe(false)
    expect(rayReconstructionWanting({ dlss_rr: 'off' }, rtx, packages('Missing'))).toBe(false)
    for (const upscaler of ['off', 'fsr', 'dittosr', 'xess']) {
      expect(rayReconstructionWanting({ ...on, upscaler }, rtx, packages('Missing')), upscaler).toBe(false)
    }
  })

  test('never on a card without it', () => {
    for (const gpu of ['NVIDIA GeForce GTX 1660', 'AMD Radeon RX 7900 XTX', 'Intel(R) Arc(TM) B580 Graphics', null]) {
      expect(rayReconstructionWanting(on, { gpu }, packages('Missing')), String(gpu)).toBe(false)
    }
    expect(rayReconstructionWanting(on, null, packages('Missing'))).toBe(false)
  })
})

describe('streamlineWanting', () => {
  const gpu = (name: string) => ({ gpu: name })
  const packages = (status: Package['status']): Package[] => [
    { id: 'streamline', title: '', detail: '', folder: '', status, missing: [], mismatched: [] },
  ]
  const rtx40 = gpu('NVIDIA GeForce RTX 4070 Laptop GPU')

  test('an RTX 40 or 50 with DLSS frame generation on and no Streamline', () => {
    for (const card of [rtx40, gpu('NVIDIA GeForce RTX 5090'), gpu('NVIDIA GeForce RTX 4080 SUPER')]) {
      expect(isRtx40or50(card)).toBe(true)
      expect(streamlineWanting({ frame_generation: '2x' }, card, packages('Missing'))).toBe(true)
    }
    expect(streamlineWanting({ frame_generation: '3x', frame_generator: 'dlss' }, rtx40, packages('Missing'))).toBe(
      true,
    )
  })

  test('not once it is there, off, with another generator, or on another card', () => {
    expect(streamlineWanting({ frame_generation: '2x' }, rtx40, packages('Verified'))).toBe(false)
    expect(streamlineWanting({ frame_generation: '2x' }, rtx40, packages('Installed'))).toBe(false)
    expect(streamlineWanting({ frame_generation: '2x' }, rtx40, [])).toBe(false)
    expect(streamlineWanting({}, rtx40, packages('Missing'))).toBe(false)
    expect(streamlineWanting({ frame_generation: 'off' }, rtx40, packages('Missing'))).toBe(false)
    for (const frame_generator of ['fsr', 'xefg', 'mvfg', 'ditto']) {
      expect(streamlineWanting({ frame_generation: '2x', frame_generator }, rtx40, packages('Missing'))).toBe(false)
    }
    for (const card of [
      gpu('NVIDIA GeForce RTX 3080'),
      gpu('AMD Radeon RX 7900 XTX'),
      gpu('NVIDIA GeForce GTX 1650'),
      null,
    ]) {
      expect(streamlineWanting({ frame_generation: '2x' }, card, packages('Missing'))).toBe(false)
    }
  })
})

describe('getFieldDimState', () => {
  const dim = (key: string, values: Record<string, string>) => getFieldDimState(key, values)

  test('nothing is dimmed by default', () => {
    for (const key of [
      'upscaler_mode',
      'upscaler_sharpening',
      'dlssPreset',
      'ray_reconstruction',
      'upscaler_sharpener',
      'frame_generator',
      'useMfgUnlocker',
      'gamma',
    ]) {
      expect(dim(key, {}).disabled).toBe(key === 'frame_generator')
    }
  })
  test('mode and sharpening follow the upscaler being off', () => {
    expect(dim('upscaler_mode', { upscaler: 'off' })).toEqual({ disabled: true, reason: 'upscaler-off' })
    expect(dim('upscaler_sharpening', { upscaler: 'off' })).toEqual({ disabled: true, reason: 'upscaler-off' })
    expect(dim('upscaler_mode', { upscaler: 'fsr' }).disabled).toBe(false)
    expect(dim('upscaler_mode', { upscaler: 'dlss' }).disabled).toBe(false)
    // XeSS takes the game's modes, and the game sharpens its picture as DLSS's.
    for (const key of ['upscaler_mode', 'upscaler_sharpening']) {
      expect(dim(key, { upscaler: 'xess' }).disabled).toBe(false)
    }
  })
  test('the DLSS-only settings are dimmed with the upscaler off, on FSR or on XeSS', () => {
    for (const key of ['dlssPreset', 'ray_reconstruction']) {
      expect(dim(key, { upscaler: 'xess' })).toEqual({ disabled: true, reason: 'dlss-only' })
      expect(dim(key, { upscaler: 'off' })).toEqual({ disabled: true, reason: 'dlss-only' })
      expect(dim(key, { upscaler: 'fsr' })).toEqual({ disabled: true, reason: 'dlss-only' })
      expect(dim(key, { upscaler: 'dlss' }).disabled).toBe(false)
      expect(dim(key, { upscaler: 'default' }).disabled).toBe(false)
      expect(dim(key, { upscaler: 'dittosr' }).disabled).toBe(false)
    }
  })
  test('the sharpener needs DLSS, then a sharpening that is not off', () => {
    expect(dim('upscaler_sharpener', { upscaler: 'fsr' })).toEqual({ disabled: true, reason: 'dlss-only-fsr-rcas' })
    expect(dim('upscaler_sharpener', { upscaler: 'off' })).toEqual({ disabled: true, reason: 'dlss-only-fsr-rcas' })
    expect(dim('upscaler_sharpener', { upscaler: 'dlss', upscaler_sharpening: 'off' })).toEqual({
      disabled: true,
      reason: 'sharpening-off',
    })
    expect(dim('upscaler_sharpener', { upscaler: 'dlss', upscaler_sharpening: '0.5' }).disabled).toBe(false)
  })
  test('the generator follows frame generation', () => {
    for (const fg of [undefined, 'default', 'off']) {
      const values: Record<string, string> = fg ? { frame_generation: fg } : {}
      expect(dim('frame_generator', values)).toEqual({ disabled: true, reason: 'frame-generation-off' })
    }
    expect(dim('frame_generator', { frame_generation: '2x' }).disabled).toBe(false)
  })
  test('the MFG Unlocker is never dimmed: turning it on sets the generator and frame generation itself', () => {
    for (const fg of [undefined, 'default', 'off', '2x', '3x']) {
      for (const generator of [undefined, 'default', 'dlss', 'fsr', 'mvfg', 'ditto']) {
        const values: Record<string, string> = {}
        if (fg) values.frame_generation = fg
        if (generator) values.frame_generator = generator
        expect(dim('useMfgUnlocker', values)).toEqual({ disabled: false })
      }
    }
  })
})

describe('mfgUnlockerWrites', () => {
  test('on with frame generation off or default: DLSS generator and 2x', () => {
    for (const values of [{}, { frame_generation: 'default' }, { frame_generation: 'off' }] as Values[]) {
      expect(mfgUnlockerWrites(true, values)).toEqual({
        useMfgUnlocker: true,
        settings: [
          { key: 'frame_generator', value: 'dlss' },
          { key: 'frame_generation', value: '2x' },
        ],
      })
    }
  })
  test('on with 3x and FSR: the generator becomes DLSS and the 3x stays', () => {
    expect(mfgUnlockerWrites(true, { frame_generation: '3x', frame_generator: 'fsr' })).toEqual({
      useMfgUnlocker: true,
      settings: [{ key: 'frame_generator', value: 'dlss' }],
    })
  })
  test('on with the generator at default (not written): DLSS is written explicitly', () => {
    expect(mfgUnlockerWrites(true, { frame_generation: '4x', frame_generator: 'default' }).settings).toEqual([
      { key: 'frame_generator', value: 'dlss' },
    ])
  })
  test('on when it is already DLSS with frame generation on: no setting write', () => {
    expect(mfgUnlockerWrites(true, { frame_generation: '2x', frame_generator: 'dlss' })).toEqual({
      useMfgUnlocker: true,
      settings: [],
    })
  })
  test('on is the same on every card: the hardware does not matter', () => {
    const values = { frame_generation: '3x', frame_generator: 'fsr' }
    expect(mfgUnlockerWrites(true, values, gpu('AMD Radeon RX 7900 XTX'))).toEqual(mfgUnlockerWrites(true, values))
  })

  const turnOff = { useMfgUnlocker: false, settings: [{ key: 'frame_generation', value: 'off' }] }
  const nvidia = gpu('NVIDIA GeForce RTX 3090')

  test('off with DLSS frame generation on: frame generation goes off, the generator stays', () => {
    for (const frame_generation of ['2x', '3x', '4x']) {
      expect(mfgUnlockerWrites(false, { frame_generation, frame_generator: 'dlss' }, nvidia)).toEqual(turnOff)
    }
    expect(mfgUnlockerWrites(false, { frame_generation: '2x', frame_generator: 'dlss' })).toEqual(turnOff)
  })
  test('off with the generator at default on an NVIDIA card (the common RTX 20/30 case): frame generation goes off', () => {
    expect(mfgUnlockerWrites(false, { frame_generation: '2x' }, nvidia)).toEqual(turnOff)
    expect(mfgUnlockerWrites(false, { frame_generation: '2x', frame_generator: 'default' }, nvidia)).toEqual(turnOff)
    for (const bare of ['RTX3090', 'GTX1080 Ti', 'RTX 4070']) {
      expect(mfgUnlockerWrites(false, { frame_generation: '2x' }, gpu(bare))).toEqual(turnOff)
    }
  })
  test('off with the generator at default and a card that is not known: frame generation goes off', () => {
    expect(mfgUnlockerWrites(false, { frame_generation: '2x' })).toEqual(turnOff)
    expect(mfgUnlockerWrites(false, { frame_generation: '2x' }, null)).toEqual(turnOff)
    expect(mfgUnlockerWrites(false, { frame_generation: '2x' }, gpu(null))).toEqual(turnOff)
  })
  test('off with the generator at default on an AMD or Intel card: nothing else is written', () => {
    for (const name of ['AMD Radeon RX 7900 XTX', 'Intel(R) Arc(TM) A770 Graphics']) {
      expect(mfgUnlockerWrites(false, { frame_generation: '2x' }, gpu(name))).toEqual({
        useMfgUnlocker: false,
        settings: [],
      })
    }
  })
  test('off with another generator (FSR and the rest): frame generation stays', () => {
    for (const frame_generator of ['fsr', 'mvfg', 'ditto']) {
      expect(mfgUnlockerWrites(false, { frame_generation: '2x', frame_generator }, nvidia)).toEqual({
        useMfgUnlocker: false,
        settings: [],
      })
    }
  })
  test('off with frame generation already off or default: nothing is written', () => {
    for (const values of [
      {},
      { frame_generation: 'off', frame_generator: 'dlss' },
      { frame_generation: 'default', frame_generator: 'dlss' },
      { frame_generation: 'off' },
    ] as Values[]) {
      expect(mfgUnlockerWrites(false, values, nvidia)).toEqual({ useMfgUnlocker: false, settings: [] })
    }
  })
})

describe('advancedCacheDir', () => {
  test('the cache folder the advanced options name, read as PLAY reads them (process.rs run_cache_dir): the last one passed, quotes off; none when unset or empty', () => {
    expect(advancedCacheDir('')).toBe('')
    expect(advancedCacheDir('LEONIDA_X=1')).toBe('')
    expect(advancedCacheDir('LEONIDA_X=1; LEONIDA_CACHE_DIR = "D:/other cache"')).toBe('D:/other cache')
    expect(advancedCacheDir('LEONIDA_CACHE_DIR=D:/a\nLEONIDA_CACHE_DIR=D:/b')).toBe('D:/b')
    expect(advancedCacheDir('LEONIDA_CACHE_DIR=D:/a; LEONIDA_CACHE_DIR=')).toBe('')
    expect(advancedCacheDir('leonida_cache_dir=D:/a')).toBe('')
    expect(advancedCacheDir('LEONIDA_CACHE_DIR=D:/a"b')).toBe('')
  })
})

describe('advancedWrongParts', () => {
  test('good parts give nothing', () => {
    expect(advancedWrongParts('LEONIDA_A=1; LEONIDA_B = "two words"\nLEONIDA_C=\'x\'')).toEqual([])
    expect(advancedWrongParts('')).toEqual([])
    expect(advancedWrongParts(' ; \n ;')).toEqual([])
  })
  test('two on one line with a space between them are two, in quotes they are one value', () => {
    const line = 'LEONIDA_A=b8e4 LEONIDA_B=1'
    expect([advancedWrongParts(line), advancedValue(line, 'LEONIDA_A'), advancedValue(line, 'LEONIDA_B')]).toEqual([
      [],
      'b8e4',
      '1',
    ])
    expect(advancedValue('LEONIDA_A=C:\\My games LEONIDA_B=1', 'LEONIDA_A')).toBe('C:\\My games')
    expect(advancedValue("LEONIDA_A='x LEONIDA_B=1'", 'LEONIDA_A')).toBe('x LEONIDA_B=1')
  })

  test('a part without = is wrong', () => {
    expect(advancedWrongParts('LEONIDA_A')).toEqual(['LEONIDA_A'])
  })
  test('a name not starting with LEONIDA_, or with bad characters, is wrong', () => {
    expect(advancedWrongParts('FOO=1; LEONIDA_a=1; LEONIDA_=1')).toEqual(['FOO=1', 'LEONIDA_a=1', 'LEONIDA_=1'])
    expect(advancedWrongParts(`LEONIDA_${'A'.repeat(64)}=1`)).toEqual([])
    expect(advancedWrongParts(`LEONIDA_${'A'.repeat(65)}=1`)).toHaveLength(1)
  })
  test('a double quote or NUL inside a value is wrong (quotes around it are not)', () => {
    expect(advancedWrongParts('LEONIDA_A=a"b')).toEqual(['LEONIDA_A=a"b'])
    expect(advancedWrongParts('LEONIDA_A="ok"')).toEqual([])
    expect(advancedWrongParts('LEONIDA_A=a\0b')).toEqual(['LEONIDA_A=a\0b'])
  })
})

describe('isRtx20or30', () => {
  test.each([
    ['NVIDIA GeForce RTX 3090', true],
    ['NVIDIA GeForce RTX 2080 Ti', true],
    ['NVIDIA GeForce RTX 3060', true],
    ['NVIDIA GeForce RTX 4090', false],
    ['NVIDIA GeForce RTX 5070 Ti', false],
    ['NVIDIA GeForce GTX 1080', false],
    ['AMD Radeon RX 7900 XTX', false],
    ['NVIDIA GeForce RTX 3050', true],
  ])('%s', (name, expected) => {
    expect(isRtx20or30(gpu(name))).toBe(expected)
  })
  test('no card, or no hardware yet, is false', () => {
    expect(isRtx20or30(gpu(null))).toBe(false)
    expect(isRtx20or30(null)).toBe(false)
    expect(isRtx20or30(undefined)).toBe(false)
  })
})

describe('applyMfgDefault (once per PC)', () => {
  beforeEach(() => localStorage.clear())

  test('on for an RTX 20/30 that has it off, and never again', () => {
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 3090'), false)).toBe(true)
    expect(localStorage.getItem('mfgDefaultApplied')).toBe('1')
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 3090'), false)).toBeNull()
  })
  test('off for another card that has it on', () => {
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 4080'), true)).toBe(false)
  })
  test('nothing to change when the option already is what the card wants, but the decision is still recorded', () => {
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 3080'), true)).toBeNull()
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 3080'), false)).toBeNull()
  })
  test('waits for a card name: nothing is recorded without one', () => {
    expect(applyMfgDefault(gpu(null), true)).toBeNull()
    expect(applyMfgDefault(null, true)).toBeNull()
    expect(localStorage.getItem('mfgDefaultApplied')).toBeNull()
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 2070'), false)).toBe(true)
  })
  test('an unavailable storage changes nothing', () => {
    const broken = {
      getItem: () => {
        throw new Error('no storage')
      },
      setItem: () => {
        throw new Error('no storage')
      },
    }
    expect(applyMfgDefault(gpu('NVIDIA GeForce RTX 3090'), false, broken)).toBeNull()
  })
})

describe('runtimeNeeded (the one rule for the packages a card uses)', () => {
  const ids = ['agility', 'sdl', 'fsr', 'dlss', 'streamline', 'mfg', 'dlss-rr']
  const needed = (name: string | null) => ids.filter((id) => runtimeNeeded(id, name === null ? null : gpu(name)))

  test('an RTX 4070 uses all but the MFG Unlocker', () => {
    expect(needed('NVIDIA GeForce RTX 4070')).toEqual(['agility', 'sdl', 'fsr', 'dlss', 'streamline', 'dlss-rr'])
  })
  test('an RTX 3090 uses all of them', () => {
    expect(needed('NVIDIA GeForce RTX 3090')).toEqual(ids)
  })
  test('an AMD card uses no DLSS, Streamline or MFG package', () => {
    expect(needed('AMD Radeon RX 7900 XTX')).toEqual(['agility', 'sdl', 'fsr'])
  })
  test('a card not known yet counts as NVIDIA, without the MFG Unlocker and Ray Reconstruction', () => {
    expect(needed(null)).toEqual(['agility', 'sdl', 'fsr', 'dlss', 'streamline'])
  })
  test('a Mac uses AMD’s alone, whether its chip is known yet or not: the others are for Windows', () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    expect([needed('Apple M4 Max'), needed(null)]).toEqual([['fsr'], ['fsr']])
    agent.mockRestore()
  })
  test('Ray Reconstruction is for RTX cards of any series, by their name or the series their number gives', () => {
    for (const name of [
      'NVIDIA GeForce RTX 2060',
      'NVIDIA GeForce RTX 4070 Laptop GPU',
      'NVIDIA GeForce RTX 5090',
      'NVIDIA RTX A4000',
      'Quadro RTX 5000',
      'NVIDIA TITAN RTX',
    ]) {
      expect(runtimeNeeded('dlss-rr', gpu(name)), name).toBe(true)
    }
    for (const name of ['NVIDIA GeForce GTX 1080 Ti', 'NVIDIA GeForce GTX 1650', 'NVIDIA Quadro P2000', 'TITAN Xp']) {
      expect(runtimeNeeded('dlss-rr', gpu(name)), name).toBe(false)
      expect(runtimeNeeded('dlss', gpu(name)), name).toBe(true)
    }
    for (const name of ['AMD Radeon RX 9070 XT', 'Intel(R) Arc(TM) A770 Graphics']) {
      expect(runtimeNeeded('dlss-rr', gpu(name)), name).toBe(false)
    }
    expect(runtimeNeeded('dlss-rr', { gpu: '1wtIRo5E UdiDAR', vendor: 0x10de, series: 30 })).toBe(true)
    expect(runtimeNeeded('dlss-rr', { gpu: '1wtIRo5E UdiDAR', vendor: 0x10de, series: null })).toBe(false)
    expect(runtimeNeeded('dlss-rr', { gpu: 'NVIDIA GeForce RTX 4070', vendor: 0x1002 })).toBe(false)
  })
})

describe('autoInstallIds (legacy autoInstallRuntimes)', () => {
  const pkg = (id: string, status: Package['status'] = 'Missing'): Package => ({
    id,
    title: id,
    detail: '',
    folder: '',
    status,
    missing: [],
    mismatched: [],
  })
  // runtimes.rs's packages, all missing.
  const all = ['agility', 'sdl', 'dlss', 'fsr', 'streamline', 'mfg', 'dlss-rr'].map((id) => pkg(id))

  test('an RTX 30 gets every missing package, the MFG Unlocker included', () => {
    expect(autoInstallIds(all, gpu('NVIDIA GeForce RTX 3090'))).toEqual([
      'agility',
      'sdl',
      'dlss',
      'fsr',
      'streamline',
      'mfg',
      'dlss-rr',
    ])
  })

  test('an RTX 40 gets the NVIDIA packages but not the MFG Unlocker', () => {
    const expected = ['agility', 'sdl', 'dlss', 'fsr', 'streamline', 'dlss-rr']
    expect(autoInstallIds(all, gpu('NVIDIA GeForce RTX 4070'))).toEqual(expected)
  })

  test('a GTX gets neither the MFG Unlocker nor Ray Reconstruction', () => {
    const expected = ['agility', 'sdl', 'dlss', 'fsr', 'streamline']
    expect(autoInstallIds(all, gpu('NVIDIA GeForce GTX 1650'))).toEqual(expected)
  })

  test('a card that is not NVIDIA gets no DLSS, Streamline or MFG package', () => {
    expect(autoInstallIds(all, gpu('AMD Radeon RX 7900 XTX'))).toEqual(['agility', 'sdl', 'fsr'])
  })

  test('a card not known yet counts as NVIDIA, but the MFG Unlocker and Ray Reconstruction wait for an RTX name', () => {
    const expected = ['agility', 'sdl', 'dlss', 'fsr', 'streamline']
    expect(autoInstallIds(all, null)).toEqual(expected)
    expect(autoInstallIds(all, gpu(null))).toEqual(expected)
  })

  test('AMD’s denoiser installs itself on a Radeon RX 9000 alone, though it is a package on request', () => {
    const denoiser = { ...pkg('fsr-rr'), onRequest: true }
    const names = (gpuName: string | null) => autoInstallIds([pkg('fsr'), denoiser], gpu(gpuName))
    for (const name of ['AMD Radeon RX 9070 XT', 'AMD Radeon(TM) RX 9060 XT', 'AMD Radeon AI PRO R9700']) {
      expect(names(name), name).toEqual(['fsr', 'fsr-rr'])
    }
    for (const name of [
      'AMD Radeon RX 7900 XTX',
      'AMD Radeon R9 390',
      'AMD Radeon RX 9070 XT (RADV GFX1201)',
      'NVIDIA GeForce RTX 4070',
      null,
    ]) {
      expect(names(name), String(name)).toEqual(['fsr'])
    }
    const there = { ...denoiser, status: 'Verified' as const }
    expect(autoInstallIds([there], gpu('AMD Radeon RX 9070 XT'))).toEqual([])
  })

  test('only Missing packages: one on disk with other files (Installed) or Verified is left alone', () => {
    const list = [pkg('agility', 'Verified'), pkg('sdl', 'Installed'), pkg('fsr')]
    expect(autoInstallIds(list, gpu('NVIDIA GeForce RTX 3090'))).toEqual(['fsr'])
  })
})

test("DLSS runs on an RTX, and on a Mac, whose MetalFX goes by that name; nothing else of NVIDIA's does", () => {
  const card = (gpu: string | null, vendor: number | null = null) => ({ gpu, vendor, series: null })
  expect(hasDlss(card('NVIDIA GeForce RTX 4070', 0x10de))).toBe(true)
  expect(hasDlss(card('AMD Radeon RX 9070 XT', 0x1002))).toBe(false)
  expect(hasDlss(card(null))).toBe(false)
  expect([hasDlss(card('Apple M4 Max')), isNvidiaOrUnknown(card('Apple M4 Max'))]).toEqual([true, false])
})

describe('isNvidiaOrUnknown (the one NVIDIA rule: runtime packages, driver profile, upscaling preset)', () => {
  test.each([
    ['NVIDIA GeForce RTX 3090', true],
    ['NVIDIA GeForce GTX 1080 Ti', true],
    ['GeForce RTX 4070', true],
    ['RTX 2060', true],
    ['NVIDIA Quadro P2000', true],
    ['Quadro RTX 4000', true],
    ['TITAN Xp', true],
    ['AMD Radeon RX 7900 XTX', false],
    ['Intel(R) Arc(TM) A770 Graphics', false],
    ['Microsoft Basic Render Driver', false],
  ])('%s: %s', (gpu, nvidia) => {
    expect(isNvidiaOrUnknown({ gpu })).toBe(nvidia)
  })

  test('a card whose name is not known yet is taken for NVIDIA (legacy isNvidiaGpu)', () => {
    expect(isNvidiaOrUnknown(null)).toBe(true)
    expect(isNvidiaOrUnknown(undefined)).toBe(true)
    expect(isNvidiaOrUnknown({ gpu: '' })).toBe(true)
  })

  test('goes by the PCI vendor before the name, which can be anything', () => {
    const scrambled = { gpu: '1wtIRo5E UdiDAR', vendor: 0x10de, series: 30 }
    expect(isNvidiaOrUnknown(scrambled)).toBe(true)
    expect(isNvidiaOrUnknown({ gpu: 'NVIDIA GeForce RTX 4070', vendor: 0x1002 })).toBe(false)
    expect(isNvidiaOrUnknown({ gpu: 'AMD Radeon RX 7800 XT', vendor: null })).toBe(false)
    const missing = (id: string) => ({ id, status: 'Missing' }) as Package
    expect(autoInstallIds([missing('dlss'), missing('streamline'), missing('fsr')], scrambled)).toEqual([
      'dlss',
      'streamline',
      'fsr',
    ])
    // Its series too: the MFG Unlocker for this RTX 30, Streamline by itself for a 40 or 50.
    expect(autoInstallIds([missing('mfg')], scrambled)).toEqual(['mfg'])
    expect(isRtx20or30(scrambled)).toBe(true)
    expect(isRtx40or50(scrambled)).toBe(false)
    expect(isRtx40or50({ ...scrambled, series: 50 })).toBe(true)
    expect(isRtx20to40(scrambled)).toBe(true)
  })
})

describe('XeFG (Intel XeSS frame generation)', () => {
  const pkg = (id: string, status: Package['status'], onRequest?: boolean): Package => ({
    id,
    title: id,
    detail: '',
    folder: '',
    status,
    missing: [],
    mismatched: [],
    ...(onRequest === undefined ? {} : { onRequest }),
  })
  const card = (name: string | null): Pick<Hardware, 'gpu'> => ({ gpu: name })

  test('the package installed on request is never installed by itself, whatever the card', () => {
    const packages = [pkg('fsr', 'Missing', false), pkg('xess', 'Missing', true), pkg('sdl', 'Missing')]
    expect(autoInstallIds(packages, card('Intel(R) Arc(TM) A770 Graphics'))).toEqual(['fsr', 'sdl'])
    expect(autoInstallIds(packages, card('NVIDIA GeForce RTX 4070'))).toEqual(['fsr', 'sdl'])
  })

  test('only a missing package installed on request is optional; on disk it is checked like the others', () => {
    expect(optionalAndMissing(pkg('xess', 'Missing', true))).toBe(true)
    expect(optionalAndMissing(pkg('xess', 'Installed', true))).toBe(false)
    expect(optionalAndMissing(pkg('xess', 'Verified', true))).toBe(false)
    expect(optionalAndMissing(pkg('fsr', 'Missing'))).toBe(false)
  })

  test('an Intel card by its name; no name yet is not Intel', () => {
    expect(isIntelGpu(card('Intel(R) Arc(TM) B580 Graphics'))).toBe(true)
    expect(isIntelGpu(card('Intel(R) Iris(R) Xe Graphics'))).toBe(true)
    expect(isIntelGpu(card('NVIDIA GeForce RTX 4070 Laptop GPU'))).toBe(false)
    expect(isIntelGpu(card('AMD Radeon RX 7800 XT'))).toBe(false)
    expect(isIntelGpu(card(null))).toBe(false)
    expect(isIntelGpu(null)).toBe(false)
  })

  test('2× only with XeFG off an Intel card', () => {
    expect(xefgTwoTimesOnly({ frame_generator: 'xefg' }, card('NVIDIA GeForce RTX 4070'))).toBe(true)
    expect(xefgTwoTimesOnly({ frame_generator: 'xefg' }, card('Intel(R) Arc(TM) A770 Graphics'))).toBe(false)
    expect(xefgTwoTimesOnly({ frame_generator: 'dlss' }, card('NVIDIA GeForce RTX 4070'))).toBe(false)
    expect(xefgTwoTimesOnly({}, null)).toBe(false)
  })

  test('past 2× is 3x and up', () => {
    expect(['off', 'default', '2x'].map(pastTwoTimes)).toEqual([false, false, false])
    expect(['3x', '4x', '6x'].map(pastTwoTimes)).toEqual([true, true, true])
  })

  test('picking XeFG off an Intel card brings 3× and up to 2×, as the game menu does', () => {
    const nvidia = card('NVIDIA GeForce RTX 4070')
    expect(xefgWrites('frame_generator', 'xefg', { frame_generation: '4x' }, nvidia)).toEqual([
      { key: 'frame_generation', value: '2x' },
    ])
    expect(xefgWrites('frame_generator', 'xefg', { frame_generation: '2x' }, nvidia)).toEqual([])
    expect(xefgWrites('frame_generator', 'xefg', {}, nvidia)).toEqual([])
    expect(xefgWrites('frame_generator', 'dlss', { frame_generation: '4x' }, nvidia)).toEqual([])
    expect(xefgWrites('frame_generator', 'xefg', { frame_generation: '4x' }, card('Intel(R) Arc(TM) A770'))).toEqual([])
    expect(xefgWrites('frame_generation', '4x', { frame_generator: 'xefg' }, nvidia)).toEqual([])
  })
})

describe('DLSS 5 (Neural Rendering)', () => {
  const card = (name: string | null) => ({ gpu: name })
  test.each([
    ['NVIDIA GeForce RTX 5090', true],
    ['NVIDIA GeForce RTX 5080', true],
    ['NVIDIA GeForce RTX 5070 Ti', true],
    ['NVIDIA GeForce RTX 5060 Laptop GPU', true],
    ['NVIDIA GeForce RTX 5050', true],
    ['NVIDIA GeForce RTX 4090', false],
    ['NVIDIA GeForce RTX 3050', false],
    ['NVIDIA GeForce RTX 2080 Ti', false],
    ['AMD Radeon RX 9070 XT', false],
    ['Intel(R) Arc(TM) B580 Graphics', false],
    [null, false],
  ])('%s is an RTX 50: %s', (name, want) => {
    expect(isRtx50(card(name))).toBe(want)
  })

  test.each([
    ['NVIDIA GeForce RTX 4090', true],
    ['NVIDIA GeForce RTX 4090D', true],
    ['NVIDIA GeForce RTX 4070 Laptop GPU', true],
    ['NVIDIA GeForce RTX 3060 Ti', true],
    ['NVIDIA GeForce RTX 3050', true],
    ['NVIDIA GeForce RTX 2080Ti', true],
    ['NVIDIA GeForce RTX 2050', true],
    ['NVIDIA GeForce RTX 5090', false],
    ['NVIDIA GeForce GTX 1080 Ti', false],
    ['AMD Radeon RX 9070 XT', false],
    [null, false],
  ])('%s is an RTX 20, 30 or 40: %s', (name, want) => {
    expect(isRtx20to40(card(name))).toBe(want)
  })

  // The names of the game's own tests (crates/leonida-gpu: `rtx_20_30_and_40_cards_are_told_by_name` in dlssnr.rs and
  // `nvidia_blackwell_tests` in host.rs): the launcher must offer DLSS 5 on the cards the game runs it on.
  test.each([
    'NVIDIA GeForce RTX 2050 Laptop GPU',
    'GeForce RTX 2080Ti',
    'nvidia geforce rtx 3060',
    'NVIDIA GeForce RTX 3070 Ti Laptop GPU',
    'NVIDIA GeForce RTX 4070 Laptop GPU',
    'NVIDIA GeForce RTX 4080 SUPER',
    'NVIDIA GeForce RTX 4090D',
    'NVIDIA RTX A4500',
    'RTX A2000 12GB',
    'RTX A5500 Laptop GPU',
    'RTX 2000 Ada Generation',
    'NVIDIA RTX 4000 SFF Ada Generation',
    'NVIDIA RTX 5000 Ada Generation',
    'RTX 3500 Ada Laptop GPU',
  ])('%s takes the compatibility build, as in the game', (name) => {
    expect([isRtx50(card(name)), isRtx20to40(card(name)), isRtxCard(card(name))]).toEqual([false, true, true])
  })

  test.each([
    'NVIDIA GeForce RTX 5060 Laptop GPU',
    'NVIDIA RTX PRO 6000 Blackwell Workstation Edition',
    'RTX 5000 Blackwell',
  ])("%s takes NVIDIA's DLL, as in the game", (name) => {
    expect([isRtx50(card(name)), isRtx20to40(card(name)), isRtxCard(card(name))]).toEqual([true, false, true])
  })

  test.each([
    'NVIDIA GeForce GTX 1080 Ti',
    'GeForce GTX 1660 SUPER',
    'GeForce RTX 2000',
    'GeForce RTX 4090fake',
    'Quadro RTX 5000',
    'NVIDIA Quadro RTX 5000',
    'RTX A9999',
    'RTX 9000 Ada Generation',
    'AMD Radeon RX 7900 XTX',
    '',
  ])('%s takes neither, as in the game', (name) => {
    expect([isRtx50(card(name)), isRtx20to40(card(name)), isRtxCard(card(name))]).toEqual([false, false, false])
  })

  test('settings.ini says: off when absent (the game default), on only for on', () => {
    expect(neuralRenderingOn({})).toBe(false)
    expect(neuralRenderingOn({ neural_rendering: 'default' })).toBe(false)
    expect(neuralRenderingOn({ neural_rendering: 'off' })).toBe(false)
    expect(neuralRenderingOn({ neural_rendering: 'on' })).toBe(true)
    expect('dlssNr' in defaultLaunch).toBe(false)
  })

  test('the frame generation warning holds only with both on', () => {
    expect(dlssNrWithFrameGeneration({ neural_rendering: 'on', frame_generation: '2x' })).toBe(true)
    expect(dlssNrWithFrameGeneration({ neural_rendering: 'on', frame_generation: 'off' })).toBe(false)
    expect(dlssNrWithFrameGeneration({ neural_rendering: 'on' })).toBe(false)
    expect(dlssNrWithFrameGeneration({ neural_rendering: 'off', frame_generation: '4x' })).toBe(false)
    expect(dlssNrWithFrameGeneration({ frame_generation: '4x' })).toBe(false)
  })
})

describe("the F1 menu file under the launcher's defaults", () => {
  const launch = (over: Partial<LaunchOptions> = {}): LaunchOptions =>
    ({ displayMode: 'default', streamBudget: null, cardBudget: null, useMfgUnlocker: false, ...over }) as LaunchOptions
  const values: Values = {
    taa: 'on',
    'menu_style.display_mode': 'windowed',
    'menu_style.stream_budget': '4000',
    'menu_style.card_budget': '6144',
    'menu_style.mfg_unlocker': '1',
  }

  test("a row at the launcher's default shows the F1 choice; one the launcher changed, or another option, does not", () => {
    expect(f1Choice('displayMode', launch(), launch(), values)).toBe('windowed')
    expect(f1Choice('streamBudget', launch(), launch(), values)).toBe('4000')
    expect(f1Choice('cardBudget', launch(), launch(), values)).toBe('6144')
    expect(f1Choice('useMfgUnlocker', launch(), launch(), values)).toBe('1')
    expect(f1Choice('displayMode', launch({ displayMode: 'borderless' }), launch(), values)).toBeNull()
    expect(f1Choice('streamBudget', launch({ streamBudget: 3000 }), launch(), values)).toBeNull()
    expect(f1Choice('displayMode', launch(), launch(), { taa: 'on' })).toBeNull()
    expect(f1Choice('dlssPreset', launch(), launch(), values)).toBeNull()
  })

  test('the MFG Unlocker shows on when the launcher or the F1 menu has it on', () => {
    expect(mfgUnlockerShown({ useMfgUnlocker: false }, values)).toBe(true)
    expect(mfgUnlockerShown({ useMfgUnlocker: true }, {})).toBe(true)
    expect(mfgUnlockerShown({ useMfgUnlocker: false }, {})).toBe(false)
    expect(mfgUnlockerShown({ useMfgUnlocker: false }, { 'menu_style.mfg_unlocker': '0' })).toBe(false)
  })

  test('turned off, the switch takes the F1 choice out of the file; nothing otherwise', () => {
    expect(mfgUnlockerMenuWrite(false, values)).toEqual({ key: 'menu_style.mfg_unlocker', value: 'default' })
    expect(mfgUnlockerMenuWrite(false, {})).toBeNull()
    expect(mfgUnlockerMenuWrite(true, values)).toBeNull()
  })
})

test('the native engine is the default from 8 GB on, on the cards it is good on', () => {
  const pc = (gpu: string, gb: number, platform = 'windows') => ({
    gpu,
    platform,
    vramBytes: gb * 1024 ** 3 - 4 * 1024 ** 2,
    logicalCores: 16,
    os: '',
  })
  const yes = [
    pc('NVIDIA GeForce RTX 2080', 8),
    pc('NVIDIA GeForce RTX 4070 Laptop GPU', 8),
    pc('NVIDIA GeForce RTX 5090', 32),
    pc('AMD Radeon RX 6650 XT', 8),
    pc('AMD Radeon RX 7600M XT', 8),
    pc('AMD Radeon RX 9070 XT', 16),
  ]
  const no = [
    pc('NVIDIA GeForce RTX 3050', 6),
    pc('NVIDIA GeForce GTX 1080', 8),
    pc('AMD Radeon RX 5700 XT', 8),
    pc('Intel(R) Arc(TM) B580 Graphics', 12),
    pc('NVIDIA GeForce RTX 4090', 24, 'linux'),
    null,
  ]
  expect(yes.map(nativeByDefault)).toEqual(yes.map(() => true))
  expect(no.map(nativeByDefault)).toEqual(no.map(() => false))
})
