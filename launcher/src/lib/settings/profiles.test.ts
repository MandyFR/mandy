import { describe, expect, test } from 'vitest'
import type { Definition, Hardware, Values } from '../backend/types'
import {
  PROFILE_IDS,
  PROFILE_KEYS,
  activeProfile,
  profileSettings,
  profileWrites,
  textureForMemory,
  type ProfileId,
} from './profiles'

const card = (gpu: string | null, gb: number | null): Hardware => ({
  gpu,
  vramBytes: gb === null ? null : gb * 2 ** 30,
  logicalCores: 16,
  os: 'Windows 11',
})
const RTX_8 = card('NVIDIA GeForce RTX 4070 Laptop GPU', 7.99)
const RTX_12 = card('NVIDIA GeForce RTX 4070', 11.99)
const RADEON = card('AMD Radeon RX 7900 XTX', 24)
const UNKNOWN = card(null, null)

/** The settings after a profile was applied over `values`. */
function applied(id: ProfileId, hardware: Hardware, values: Values = {}, launch = { console: 'series-s' }) {
  const writes = profileWrites(profileSettings(id, hardware), values)
  const next: Values = { ...values }
  for (const [key, value] of Object.entries(writes)) {
    if (key === 'console') launch = { console: value }
    else if (value === 'default') delete next[key]
    else next[key] = value
  }
  return { launch, values: next, writes }
}

describe('what a profile sets', () => {
  test('on an RTX card with 12 GB', () => {
    const of = (id: ProfileId) => profileSettings(id, RTX_12)
    expect(of('performance')).toEqual({
      preset: 'series-s',
      upscaler: 'dlss',
      mode: 'quality',
      texture: 'default',
    })
    expect(of('balanced')).toEqual({ preset: 'series-x', upscaler: 'dlss', mode: 'quality', texture: 'default' })
    expect(of('quality')).toEqual({ preset: 'ps5-pro', upscaler: 'dlss', mode: 'quality', texture: 'default' })
    expect(of('ultra')).toEqual({ preset: 'ps5-pro', upscaler: 'dlss', mode: 'native', texture: 'default' })
  })

  test('FSR on a card without DLSS', () => {
    for (const id of PROFILE_IDS) expect(profileSettings(id, RADEON).upscaler).toBe('fsr')
    expect(profileSettings('balanced', card('NVIDIA GeForce GTX 1080', 8)).upscaler).toBe('fsr')
  })

  // Measured on an M4 Max: MetalFX from more than half the size costs the frames its 30 a second are made of (docs/macos.md).
  test('on a Mac, MetalFX at Performance up to the Series X', () => {
    const of = (id: ProfileId) => profileSettings(id, card('Apple M4 Max', null))
    expect(of('performance')).toEqual({ preset: 'series-s', upscaler: 'dlss', mode: 'performance', texture: null })
    expect(of('balanced')).toEqual({ preset: 'series-x', upscaler: 'dlss', mode: 'performance', texture: null })
    expect([of('quality').mode, of('ultra').mode]).toEqual(['quality', 'native'])
  })

  // The bounds of `tier` (recommend.rs): a driver reports a little under the nominal size.
  test.each([
    [null, null],
    [0, null],
    [5.9, '2 levels down'],
    [6999 / 1024, '2 levels down'],
    [7000 / 1024, '1 level down'],
    [7.99, '1 level down'],
    [8999 / 1024, '1 level down'],
    [9000 / 1024, 'default'],
    [10, 'default'],
    [24, 'default'],
  ])('the textures of a card with %s GB: %s', (gb, texture) => {
    expect(textureForMemory(gb === null ? null : gb * 2 ** 30)).toBe(texture)
    const of = (id: ProfileId) => profileSettings(id, card('NVIDIA GeForce RTX 4060', gb)).texture
    for (const id of PROFILE_IDS.slice(1)) expect(of(id)).toBe(texture)
    // The Series S leaves a card of 8 GB room for the whole textures.
    expect(of('performance')).toBe(texture === '1 level down' ? 'default' : texture)
  })

  test('Ultra takes the sharpest mode the game offers', () => {
    const offers = (...choices: string[]): Definition[] => [
      {
        key: 'upscaler_mode',
        label: '',
        description: '',
        choices,
        defaultDetail: null,
        advanced: false,
        launchOnly: false,
      },
    ]
    expect(profileSettings('ultra', RTX_12, offers('native', 'quality')).mode).toBe('native')
    expect(profileSettings('ultra', RTX_12, offers('ultra quality', 'quality', 'balanced')).mode).toBe('ultra quality')
    expect(profileSettings('ultra', RTX_12, offers('quality', 'balanced')).mode).toBe('quality')
  })

  test('writes nothing but its own five keys, whatever is set', () => {
    const own: Values = {
      frame_generation: '3x',
      frame_generator: 'fsr',
      resolution: '2560x1440',
      people_density: 'high',
      object_detail_distance: '2',
      reflex: 'off',
      upscaler: 'off',
    }
    for (const id of PROFILE_IDS) {
      for (const hardware of [RTX_8, RTX_12, RADEON, UNKNOWN]) {
        const { writes, values } = applied(id, hardware, own)
        for (const key of Object.keys(writes)) expect(PROFILE_KEYS as readonly string[]).toContain(key)
        for (const key of Object.keys(own).filter((k) => k !== 'upscaler')) expect(values[key]).toBe(own[key])
      }
    }
  })
})

describe('the profile the settings are now', () => {
  test('is the one applied, on every card', () => {
    for (const hardware of [RTX_8, RTX_12, RADEON, UNKNOWN]) {
      for (const id of PROFILE_IDS) {
        const befores: Values[] = [{}, { upscaler: 'off', texture_detail: '2 levels down' }]
        for (const before of befores) {
          const { launch, values } = applied(id, hardware, before)
          expect(activeProfile(launch, values, hardware)).toBe(id)
        }
      }
    }
  })

  test('is none once one of its settings is another', () => {
    const { launch, values } = applied('balanced', RTX_12)
    const active = (change: Values, console = launch.console) =>
      activeProfile({ console }, { ...values, ...change }, RTX_12)
    expect(active({})).toBe('balanced')
    expect(active({ upscaler_mode: 'performance' })).toBeNull()
    expect(active({ upscaler: 'fsr' })).toBeNull()
    expect(active({ upscaler: 'off' })).toBeNull()
    expect(active({ texture_detail: '1 level down' })).toBeNull()
    // (On a card of 12 GB the two consoles' profiles differ by the console alone.)
    expect(active({}, 'series-s')).toBe('performance')
    expect(active({ picture_preset: 'ps5-pro' })).toBe('quality')
    // What a profile does not touch does not take the player out of it.
    expect(active({ frame_generation: '2x', gamma: '18', resolution: '1920x1080' })).toBe('balanced')
  })

  test('takes a default for what the game does with it', () => {
    const { launch, values } = applied('balanced', RTX_12)
    expect(activeProfile(launch, { ...values, texture_detail: 'full' }, RTX_12)).toBe('balanced')
    expect(activeProfile(launch, { ...values, upscaler: 'default' }, RTX_12)).toBe('balanced')
    // A new install: the upscaler's own default is Performance, which is no profile's.
    expect(activeProfile({ console: 'series-s' }, {}, RTX_12)).toBeNull()
  })

  test('a card that is not known keeps its upscaler and its textures', () => {
    expect(profileWrites(profileSettings('quality', UNKNOWN), { upscaler: 'dittosr' })).toEqual({
      console: 'series-x',
      picture_preset: 'ps5-pro',
      upscaler_mode: 'quality',
    })
    expect(profileWrites(profileSettings('quality', null), { upscaler: 'off' })).toMatchObject({ upscaler: 'default' })
  })
})
