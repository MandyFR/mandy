import { afterEach, describe, expect, test, vi } from 'vitest'
import { currentName, modeLabel, upscalerName } from './upscalingLabel'

const RTX = { gpu: 'NVIDIA GeForce RTX 4070', vendor: 0x10de, series: 40 } as never
const M4 = { gpu: 'Apple M4 Max', vendor: null, series: null } as never

afterEach(() => {
  vi.restoreAllMocks()
})

describe('the upscaler by its name', () => {
  test('the one chosen, else the one the game takes on this card', () => {
    expect(upscalerName('dlss', RTX)).toBe('DLSS')
    expect(upscalerName('default', RTX)).toBe('DLSS')
    expect(upscalerName('default', { gpu: 'AMD Radeon RX 7900 XTX', vendor: 0x1002 } as never)).toBe('FSR')
    expect(upscalerName('default', null)).toBeNull()
    expect(upscalerName('off', RTX)).toBeNull()
    expect(modeLabel('DLSS', 'quality')).toBe('DLSS Quality')
    expect(modeLabel('DLSS', 'native')).toBe('DLAA')
    expect(modeLabel(null, 'quality')).toBe('Quality')
  })

  test('on a Mac it is MetalFX, which has no DLAA', () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    expect(upscalerName('dlss', M4)).toBe('MetalFX')
    expect(upscalerName('default', M4)).toBe('MetalFX')
    expect(modeLabel(currentName({}, M4), 'performance')).toBe('MetalFX Performance')
    expect(modeLabel(currentName({ upscaler: 'dlss' }, M4), 'native')).toBe('MetalFX Native')
  })
})
