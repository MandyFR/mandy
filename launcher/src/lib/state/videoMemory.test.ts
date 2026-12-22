import { describe, expect, test } from 'vitest'
import { testConfig, testDefinition } from './fixtures/videoMemory'
import type { Values, VideoMemory } from '../backend/types'
import { memoryFix, memoryView } from './videoMemory'

const GPU = 'NVIDIA GeForce RTX 4070 Laptop GPU'
const definitions = [
  testDefinition('texture_detail', ['full', '1 level down', '2 levels down'], 'full'),
  testDefinition('upscaler_mode', ['native', 'quality', 'balanced', 'performance'], 'performance'),
  testDefinition('frame_generation', ['off', '2x', '3x'], 'off'),
]
const measured = (settings: Values = {}, more: Partial<VideoMemory> = {}): VideoMemory => ({
  gpu: GPU,
  driver: '1',
  usedMb: 6000,
  budgetMb: 7000,
  samples: 100,
  over: 0,
  at: 1,
  settings: { console: 'series-x', resolution: 'default', ...settings },
  ...more,
})
const view = (measure: VideoMemory | null | undefined, values: Values = {}, launch = {}, gpu: string | null = GPU) =>
  memoryView(measure, { gpu }, testConfig(launch), values, definitions)

describe('memoryView', () => {
  test('no measure, no number', () => {
    expect(view(null)).toEqual({ kind: 'none' })
    expect(view(undefined)).toEqual({ kind: 'none' })
    expect(view(measured({}, { budgetMb: 0 }))).toEqual({ kind: 'none' })
  })

  test('of this card only', () => {
    expect(view(measured(), {}, {}, 'NVIDIA GeForce RTX 5090')).toEqual({ kind: 'other-card' })
    expect(view(measured(), {}, {}, null)).toEqual({ kind: 'other-card' })
  })

  test('over for good, for a moment, or not', () => {
    const state = (over: number) => (view(measured({}, { over })) as { state?: string }).state
    expect([0, 1, 2, 3, 60].map(state)).toEqual(['ok', 'brief', 'brief', 'over', 'over'])
  })

  test('of these settings only: what takes memory, a default being what the game does with it', () => {
    const kind = (then: Values, now: Values, launch = {}) => view(measured(then), now, launch).kind
    expect(kind({}, {})).toBe('measured')
    expect(kind({ upscaler_mode: 'quality' }, { upscaler_mode: 'quality' })).toBe('measured')
    expect(kind({ upscaler_mode: 'quality' }, { upscaler_mode: 'balanced' })).toBe('other-settings')
    expect(kind({ upscaler_mode: 'performance' }, {})).toBe('measured')
    expect(kind({}, { texture_detail: '1 level down' })).toBe('other-settings')
    expect(kind({}, { texture_detail: 'full' })).toBe('measured')
    expect(kind({}, {}, { console: 'series-s' })).toBe('other-settings')
    expect(kind({}, { picture_preset: 'ps5-pro' })).toBe('other-settings')
    expect(kind({}, {}, { resolution: '2560x1440' })).toBe('other-settings')
    expect(kind({}, {}, { streamBudget: 4000 })).toBe('other-settings')
    expect(kind({ streamBudget: '4000' }, {}, { streamBudget: 4000 })).toBe('measured')
    // The generator matters while there is one at work.
    expect(kind({ frame_generation: '2x' }, {})).toBe('other-settings')
    expect(kind({}, { frame_generator: 'fsr' })).toBe('measured')
    expect(kind({ frame_generation: '2x' }, { frame_generation: '2x', frame_generator: 'fsr' })).toBe('other-settings')
    // What takes no memory to speak of.
    expect(kind({}, { gamma: '18', reflex: 'boost', motion_blur: 'off' })).toBe('measured')
  })
})

describe('memoryFix: one step at a time, the least seen first', () => {
  test('from the heaviest settings down to the last step', () => {
    let values: Values = {
      picture_preset: 'ps5-pro',
      upscaler: 'dlss',
      upscaler_mode: 'native',
      frame_generation: '2x',
    }
    let console = 'series-x'
    const steps: string[] = []
    for (let i = 0; i < 20; i++) {
      const fix = memoryFix(testConfig({ console }), values, definitions)
      if (!fix) break
      steps.push(`${fix.what} ${fix.value}`)
      const { console: next, ...rest } = fix.writes
      console = next ?? console
      values = { ...values, ...rest }
    }
    expect(steps).toEqual([
      'texture 1 level down',
      'frame-generation off',
      'mode ultra quality',
      'mode quality',
      'mode balanced',
      'mode performance',
      'console series-x',
      'console series-s',
      'texture 2 levels down',
    ])
  })

  test('nothing under Performance, and no mode without an upscaler', () => {
    const down = { texture_detail: '2 levels down' }
    expect(
      memoryFix(testConfig({ console: 'series-s' }), { ...down, upscaler_mode: 'performance' }, definitions),
    ).toBeNull()
    expect(
      memoryFix(testConfig({ console: 'series-s' }), { ...down, upscaler_mode: 'ultra performance' }, definitions),
    ).toBeNull()
    expect(
      memoryFix(
        testConfig({ console: 'series-s' }),
        { ...down, upscaler: 'off', upscaler_mode: 'quality' },
        definitions,
      ),
    ).toBeNull()
  })
})
