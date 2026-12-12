import { describe, expect, test } from 'vitest'
import { TEST_LAUNCH } from '../../lib/state/fixtures/testConfig'
import { QUICK_ROWS, isTextLaunchKey } from './quick'

describe('the launch options a quick row may write', () => {
  test('a text option is one: the drawer writes its value as it is', () => {
    expect(isTextLaunchKey('console', TEST_LAUNCH)).toBe(true)
    expect(isTextLaunchKey('resolution', TEST_LAUNCH)).toBe(true)
  })

  test('a switch, a number or an unset number is not: a control’s text must never land in it', () => {
    expect(isTextLaunchKey('ultrawide', TEST_LAUNCH)).toBe(false)
    expect(isTextLaunchKey('subrenderWorkers', TEST_LAUNCH)).toBe(false)
    expect(isTextLaunchKey('streamBudget', TEST_LAUNCH)).toBe(false)
  })

  test('every launch row of the drawer holds text, so none of its changes is dropped', () => {
    const launchRows = QUICK_ROWS.flatMap((row) => (row.source.kind === 'launch' ? [row.source.key] : []))
    expect(launchRows).toEqual(['console', 'resolution'])
    for (const key of launchRows) expect(isTextLaunchKey(key, TEST_LAUNCH), key).toBe(true)
  })
})
