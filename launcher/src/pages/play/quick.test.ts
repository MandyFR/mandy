import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Definition } from '../../lib/backend/types'
import { TEST_LAUNCH, testConfig } from '../../lib/state/fixtures/testConfig'
import { QUICK_ROWS, isTextLaunchKey, quickChoices, quickLabel, quickValue } from './quick'

describe('the launch options a quick row may write', () => {
  test('a text option is one: the drawer writes its value as it is', () => {
    expect(isTextLaunchKey('console', TEST_LAUNCH)).toBe(true)
    expect(isTextLaunchKey('resolution', TEST_LAUNCH)).toBe(true)
  })

  test('a switch, a number or an unset number is not: a control’s text must never land in it', () => {
    expect(isTextLaunchKey('useMfgUnlocker', TEST_LAUNCH)).toBe(false)
    expect(isTextLaunchKey('subrenderWorkers', TEST_LAUNCH)).toBe(false)
    expect(isTextLaunchKey('streamBudget', TEST_LAUNCH)).toBe(false)
  })

  test('every launch row of the drawer holds text, so none of its changes is dropped', () => {
    const launchRows = QUICK_ROWS.flatMap((row) => (row.source.kind === 'launch' ? [row.source.key] : []))
    expect(launchRows).toEqual(['console', 'resolution'])
    for (const key of launchRows) expect(isTextLaunchKey(key, TEST_LAUNCH), key).toBe(true)
  })
})

describe('the graphics preset in the drawer', () => {
  const row = QUICK_ROWS.find((r) => r.id === 'console')!

  test('offers the two consoles and PS5 Pro, and shows the one that is on', () => {
    const config = testConfig()
    config.launch.console = 'series-x'
    expect(quickChoices(row, 'series-x', []).map((v) => quickLabel(row, v))).toEqual([
      'Series S',
      'Series X',
      'PS5 Pro',
    ])
    expect(quickValue(row, config, {})).toBe('series-x')
    expect(quickValue(row, config, { picture_preset: 'ps5-pro' })).toBe('ps5-pro')
  })
})

describe('the choices on a Mac', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })
  const told = [
    { key: 'upscaler', choices: ['off', 'dlss'] },
    { key: 'frame_generator', choices: ['dlss', 'fsr', 'mvfg'] },
    { key: 'frame_generation', choices: ['off', '2x', '3x', '4x', '5x', '6x'] },
  ] as Definition[]
  const offered = (id: string, current = 'default') =>
    quickChoices(
      QUICK_ROWS.find((r) => r.id === id)!,
      current,
      [],
      told,
    )

  test('are those it was told of, and Mandy’s own generator among them; a PC has its short lists', () => {
    expect([offered('upscaler'), offered('frame_generator')]).toEqual([
      ['default', 'off', 'dlss', 'fsr'],
      ['default', 'dlss', 'fsr'],
    ])
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    expect(offered('upscaler')).toEqual(['default', 'off', 'dlss'])
    expect(offered('frame_generator')).toEqual(['default', 'fsr', 'mvfg', 'dlss'])
    expect(offered('frame_generation', 'off')).toEqual(['off', '2x', '3x', '4x'])
    expect(offered('console', 'series-x')).toEqual(['series-s', 'series-x', 'ps5-pro'])
    // What the file has already stays on view.
    expect(offered('upscaler', 'fsr')).toEqual(['default', 'off', 'dlss', 'fsr'])
  })
})
