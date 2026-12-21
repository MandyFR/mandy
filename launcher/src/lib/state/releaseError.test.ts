import { afterEach, describe, expect, test } from 'vitest'
import { i18n } from '../i18n/index.svelte'
import { releaseError } from './releaseError'

afterEach(() => i18n.setLang('en'))

describe('what a failed update check, update or install says', () => {
  test('GitHub out of reach or refusing requests has a sentence in the player’s language', () => {
    i18n.setLang('en')
    const unreachable = new Error('[github-unreachable] GitHub cannot be reached: Connecting to x: timed out')
    const limited = '[github-rate-limited] GitHub takes no more requests from this connection for now: HTTP 403'
    expect(releaseError(unreachable)).toMatch(/^GitHub, where Mandy's versions are published, cannot be reached\./)
    expect(releaseError(limited)).toMatch(/Try again in an hour\.$/)
    i18n.setLang('fr')
    expect(releaseError(unreachable)).toMatch(/est injoignable/)
    expect(releaseError(limited)).toMatch(/Réessayez dans une heure\.$/)
  })

  test('any other message is shown as it is', () => {
    for (const text of ['disk full', '[other-code] text', 'not at the start [github-unreachable] text']) {
      expect(releaseError(new Error(text))).toBe(text)
    }
  })
})
