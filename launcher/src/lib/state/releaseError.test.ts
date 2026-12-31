import { afterEach, describe, expect, test } from 'vitest'
import { i18n } from '../i18n/index.svelte'
import { releaseError, sitesSilent } from './releaseError'

afterEach(() => i18n.setLang('en'))

describe('what a failed update check, update or install says', () => {
  test('each code of the backend has a sentence in the player’s language', () => {
    const errors = {
      unreachable: new Error('[unreachable] Neither git.forge.example nor GitHub can be reached: x: timed out'),
      limited: '[rate-limited] git.forge.example cannot be reached, and GitHub takes no more requests: HTTP 403',
      differ: '[files-differ] git.forge.example and GitHub do not have the same file for this version: v9.0.0',
      gone: '[not-available] This version of Mandy cannot be downloaded for now: no release v9.0.0',
      running: '[game-running] leonida.exe runs in C:\\Mandy\\bin: close the game, then update again',
    }
    i18n.setLang('en')
    expect(releaseError(errors.unreachable)).toBe('Mandy’s sites do not answer. You can play as usual.')
    expect(releaseError(errors.limited)).toMatch(/Try again in an hour\.$/)
    expect(releaseError(errors.differ)).toMatch(
      /do not have the same file for this version\. .* nothing was installed\./,
    )
    expect(releaseError(errors.gone)).toMatch(/^This version of Mandy cannot be downloaded for now\./)
    expect(releaseError(errors.running)).toBe('The game is still running (leonida.exe). Close it, then update again.')
    expect(releaseError('[disk-full] Writing update archive: no space (os error 112)')).toMatch(/^The disk is full/)
    expect(releaseError('[in-use] leonida.exe: in use (os error 32) (C:\\Mandy\\leonida.exe)')).toBe(
      'Another program holds leonida.exe open, the antivirus perhaps. Nothing was changed. Try again in a moment, or restart the PC first.',
    )
    expect(releaseError('[no-access] bin: denied (os error 5) (C:\\Mandy\\bin)')).toMatch(
      /^Windows does not let Mandy write/,
    )
    expect(releaseError('[mac-place] /Volumes/Mandy is no place to update Mandy in')).toMatch(
      /^Mandy can’t update itself from here\./,
    )
    expect(releaseError('[mac-kept] macOS did not let Mandy take the place of x: os error 1')).toMatch(/App Management/)
    i18n.setLang('fr')
    expect(releaseError(errors.running)).toMatch(/^Le jeu tourne encore/)
    expect(releaseError(errors.unreachable)).toMatch(/^Les sites de Mandy ne répondent pas\. Tu peux jouer/)
    expect(releaseError(errors.limited)).toMatch(/Réessaie dans une heure\.$/)
    expect(releaseError(errors.differ)).toMatch(/n’ont pas le même fichier/)
    expect(releaseError(errors.gone)).toMatch(/n’est pas disponible pour l’instant/)
  })

  test('sites that do not answer are no failure, and where Mandy was last known to be is said', () => {
    const silent =
      '[unreachable] at git.forge.example, new.example;: [unreachable] Neither git.forge.example nor GitHub'
    expect(sitesSilent(silent)).toBe(true)
    expect(releaseError(silent)).toMatch(/The last known addresses: git\.forge\.example, new\.example$/)
    expect(sitesSilent('[files-differ] text')).toBe(false)
    // Built from the public source: no address to ask, and no failure either.
    const built = '[no-places] This launcher was built without the addresses of Mandy'
    expect(sitesSilent(built)).toBe(true)
    expect(releaseError(built)).toMatch(/^This Mandy was built without the team’s addresses/)
  })

  test('any other message is shown as it is', () => {
    for (const text of ['disk full', '[other-code] text', 'not at the start [unreachable] text']) {
      expect(releaseError(new Error(text))).toBe(text)
    }
  })
})
