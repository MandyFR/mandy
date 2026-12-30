import { afterEach, describe, expect, test } from 'vitest'
import { LANGS, i18n } from '../i18n/index.svelte'
import { gameSaid, wrongBuild } from './gameSaid'

const card = (what: string, cards: string) =>
  `the graphics card of this PC cannot run the game: ${what}. Update the graphics driver first: an old one hides what a ` +
  'card can do. The game needs an NVIDIA RTX 20, an AMD RX 6000, an Intel Arc B or a newer card. This PC: ' +
  `${cards}.`
const NOTHING = ' Nothing was prepared. (LEONIDA_ANY_BUILD=1 goes on all the same.)'
const OTHER =
  'the game in this folder is version 1.0.3.0, and only version 1.0.2.1 of its Xbox Series package works. Choose the ' +
  `folder of a copy of 1.0.2.1.${NOTHING}`
const CHANGED =
  'title.exe is not the file of version 1.0.2.1: it was changed, or it was not copied whole. Put the original file back ' +
  `in the game's folder.${NOTHING}`
const UNKNOWN =
  'title.exe is not the one of version 1.0.2.1 of the Xbox Series package, the only one that works, and its own version ' +
  `cannot be told (no MicrosoftGame.config beside it). Choose the folder of a copy of 1.0.2.1.${NOTHING}`

afterEach(() => i18n.setLang('en'))

describe('what the game gave up with', () => {
  test('a refused card says what is missing, the cards and their drivers', () => {
    const line = card('it has no mesh shaders (SM 6.6)', 'A card, driver 530.00; Another card, driver not known')
    expect(gameSaid(line)).toBe(
      "This PC's graphics card cannot run the game: it has no mesh shaders (SM 6.6). Update the graphics driver first: " +
        'an old one hides what a card can do. The game needs an NVIDIA RTX 20, an AMD RX 6000, an Intel Arc B or a newer ' +
        'card. This PC: A card (driver 530.00) · Another card.',
    )
    i18n.setLang('fr')
    expect(gameSaid(line)).toMatch(/il lui manque mesh shaders \(SM 6\.6\)\. .*Ce PC\s: A card \(pilote 530\.00\)/)
  })

  test('an Arc of the A series is told in every language that it takes an Arc B', () => {
    const now = card('it has no SV_Barycentrics', 'Intel(R) Arc(TM) A750 Graphics, driver 32.0.101.9261')
    // A game of before says that any Arc will do.
    for (const line of [now, now.replace('Intel Arc B', 'Intel Arc')])
      for (const lang of LANGS) {
        i18n.setLang(lang)
        expect(gameSaid(line)).toContain('Intel Arc B')
      }
  })

  test('each thing a card can lack is said in the language', () => {
    i18n.setLang('fr')
    for (const [what, said] of [
      ['it has no DirectX ray tracing (DXR)', 'elle n’a pas le ray tracing de DirectX (DXR)'],
      ['its driver is too old for the game (no D3D12 enhanced barriers)', 'son pilote est trop ancien pour le jeu'],
      ['it has no DirectX 12 (feature level 12_0), or its driver is not installed', 'elle n’a pas DirectX 12'],
      ['it gave no DirectX 12 device', 'DirectX 12 n’a pas pu démarrer dessus. '],
      ['it gave no DirectX 12 device (Not enough memory., 0x8007000e)', 'dessus (Not enough memory., 0x8007000e). '],
      ['something the launcher does not know', 'something the launcher does not know'],
    ] as const)
      expect(gameSaid(card(what, 'no graphics card was found'))).toContain(said)
    expect(gameSaid(card('it gave no DirectX 12 device', 'no graphics card was found'))).toMatch(
      /Ce PC\s: aucune carte graphique trouvée\.$/,
    )
  })

  test('another version of the game is said in the language, and another folder mends it', () => {
    for (const lang of LANGS) {
      i18n.setLang(lang)
      for (const line of [OTHER, CHANGED, UNKNOWN]) {
        expect(wrongBuild(line)).toBe(true)
        const said = gameSaid(line)
        expect(said).toContain('1.0.2.1')
        // For who adds a build, not for a player.
        expect(said).not.toContain('LEONIDA_ANY_BUILD')
      }
      expect(gameSaid(OTHER)).toContain('1.0.3.0')
      expect(gameSaid(CHANGED)).toContain('title.exe')
    }
  })

  test('any other line is shown as the game wrote it', () => {
    expect(gameSaid('the disk is full')).toBe('The game says: the disk is full.')
    expect(gameSaid('Access is denied.')).toBe('The game says: Access is denied.')
    expect(wrongBuild('the disk is full')).toBe(false)
    expect(wrongBuild(undefined)).toBe(false)
  })
})
