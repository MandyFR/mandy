import { describe, expect, test } from 'vitest'
import { holdOf, offeredUnder } from './holds'

const QUALITY = ['default', 'low', 'medium', 'high', 'ultra']
const offered = (key: string, advanced = '') => QUALITY.filter((v) => offeredUnder(holdOf(key, advanced), v))

describe('the settings the game holds because the picture breaks above', () => {
  test.each(['rt_directional_shadows', 'tree_quality', 'imposter_quality', 'alpha_transmission', 'rt_local_shadows'])(
    '%s: the default and Low',
    (key) => expect(offered(key)).toEqual(['default', 'low']),
  )
  test('global illumination: everything but Ultra', () => {
    expect(offered('global_illumination_quality')).toEqual(['default', 'low', 'medium', 'high'])
  })
  test('any other setting is free', () => {
    expect(offered('reflection_quality')).toEqual(QUALITY)
  })
  test('its variable set to 1 in the advanced options lifts one hold, not the others', () => {
    const advanced = 'LEONIDA_RT_GI_ULTRA=1; LEONIDA_TREES_ABOVE_RETAIL=0'
    expect(offered('global_illumination_quality', advanced)).toEqual(QUALITY)
    expect(offered('tree_quality', advanced)).toEqual(['default', 'low'])
  })
})
