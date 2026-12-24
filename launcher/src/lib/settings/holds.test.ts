import { describe, expect, test } from 'vitest'
import { holdOf, offeredUnder, shownUnder } from './holds'

const QUALITY = ['default', 'low', 'medium', 'high', 'ultra']
const offered = (key: string, advanced = '') => QUALITY.filter((v) => offeredUnder(holdOf(key, advanced), v))

describe('the settings the game holds because the picture breaks above', () => {
  test('ray-traced local shadows: the default and Low', () => {
    expect(offered('rt_local_shadows')).toEqual(['default', 'low'])
  })
  test('global illumination: everything but Ultra', () => {
    expect(offered('global_illumination_quality')).toEqual(['default', 'low', 'medium', 'high'])
  })
  test('trees: nothing above Medium', () => {
    expect(offered('tree_quality')).toEqual(['default', 'low', 'medium'])
    expect(offered('tree_quality', 'LEONIDA_TREES_ABOVE_MEDIUM=1')).toEqual(QUALITY)
  })
  test.each(['rt_directional_shadows', 'imposter_quality', 'alpha_transmission', 'reflection_quality'])(
    '%s is free',
    (key) => expect(offered(key)).toEqual(QUALITY),
  )
  test('a saved value above the limit shows as what the game runs', () => {
    const shown = (key: string, value: string, advanced = '') => shownUnder(holdOf(key, advanced), value)
    expect(shown('global_illumination_quality', 'ultra')).toBe('high')
    expect(shown('global_illumination_quality', 'medium')).toBe('medium')
    expect(shown('rt_local_shadows', 'ultra')).toBe('default')
    expect(shown('tree_quality', 'ultra')).toBe('medium')
    expect(shown('tree_quality', 'high')).toBe('medium')
    expect(shown('tree_quality', 'low')).toBe('low')
    expect(shown('global_illumination_quality', 'ultra', 'LEONIDA_RT_GI_ULTRA=1')).toBe('ultra')
  })
  test('its variable set to 1 in the advanced options lifts one hold, not the other', () => {
    const advanced = 'LEONIDA_RT_GI_ULTRA=1; LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL=0'
    expect(offered('global_illumination_quality', advanced)).toEqual(QUALITY)
    expect(offered('rt_local_shadows', advanced)).toEqual(['default', 'low'])
  })
})
