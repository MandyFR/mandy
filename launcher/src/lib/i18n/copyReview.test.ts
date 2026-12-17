import { afterEach, describe, expect, test } from 'vitest'
import { i18n, t, tn, type PluralBase } from './index.svelte'
import en from './locales/en.json'

// The decisions taken when the owner read the copy sheet (2026-12-11): one word for the start state, plural families
// where a count can be 1, a recommended mark that reads right, clearer labels.

afterEach(() => i18n.setLang('en'))

describe('the start state is "Launching" everywhere', () => {
  test('English', () => {
    expect(t('play.headline.starting')).toBe('Launching')
    expect(t('play.button.starting')).toBe('LAUNCHING')
    expect(t('chip.starting')).toBe('Launching')
  })

  test('French', () => {
    i18n.setLang('fr')
    expect(t('play.headline.starting')).toBe('Lancement')
    expect(t('play.button.starting')).toBe('LANCEMENT')
    expect(t('chip.starting')).toBe('Lancement')
  })
})

describe('counts that can be 1 are plural families', () => {
  test('English', () => {
    expect(tn('console.summary', 1)).toBe('1 line')
    expect(tn('console.summary', 5)).toBe('5 lines')
    expect(tn('settings.tab.changed', 1)).toBe('1 changed from default')
    expect(tn('settings.tab.changed', 2)).toBe('2 changed from default')
    expect(tn('settings.untested.hint', 1)).toBe(
      '1 value the game reads directly. Its effect has not been checked yet.',
    )
    expect(tn('settings.untested.hint', 81)).toBe(
      '81 values the game reads directly. Their effect has not been checked yet.',
    )
    expect(tn('settings.summary.changed', 1)).toBe('1 changed from default · applies at next start')
    expect(tn('play.notice.after_minutes', 1)).toBe('It closed after 1 minute of play.')
    expect(tn('play.notice.after_minutes', 14)).toBe('It closed after 14 minutes of play.')
  })

  test('French', () => {
    i18n.setLang('fr')
    expect(tn('console.summary', 1)).toBe('1 ligne')
    expect(tn('console.summary', 5)).toBe('5 lignes')
    expect(tn('settings.tab.changed', 1)).toBe('1 réglage modifié')
    expect(tn('settings.tab.changed', 3)).toBe('3 réglages modifiés')
    expect(tn('settings.untested.hint', 1)).toBe(
      '1 valeur lue directement par le jeu. Son effet n’a pas encore été vérifié.',
    )
    expect(tn('settings.summary.changed', 1)).toBe('1 réglage modifié · s’applique au prochain lancement')
  })

  test.each(['en', 'fr', 'de', 'es', 'pt', 'ru'] as const)('%s: one minute is not worded like fourteen', (lang) => {
    i18n.setLang(lang)
    expect(tn('play.notice.after_minutes', 1)).not.toBe(tn('play.notice.after_minutes', 14))
  })

  test.each(['en', 'fr', 'de', 'es', 'pt', 'ru'] as const)(
    '%s: the "1 changed" sentence carries the number',
    (lang) => {
      i18n.setLang(lang)
      expect(tn('settings.summary.changed', 1)).toContain('1')
    },
  )
})

// CLDR: one for 1 and 21, few for 2 and 22, many for 5, 11 and 25.
describe('Russian counts', () => {
  const at = (base: PluralBase) => [1, 2, 5, 11, 21, 22, 25].map((n) => tn(base, n, { names: 'x' }))

  test('lines, minutes and saves take the right form', () => {
    i18n.setLang('ru')
    expect(at('console.summary')).toEqual([
      '1 строка',
      '2 строки',
      '5 строк',
      '11 строк',
      '21 строка',
      '22 строки',
      '25 строк',
    ])
    expect(tn('play.notice.after_minutes', 21)).toBe('Она закрылась через 21 минуту игры.')
    expect(tn('play.notice.after_minutes', 14)).toBe('Она закрылась через 14 минут игры.')
    expect(tn('setup.saves.slots', 3)).toBe('3 сохранения')
  })

  test('every plural family carries the count at each of them', () => {
    i18n.setLang('ru')
    const bases = Object.keys(en)
      .filter((id) => id.endsWith('.one'))
      .map((id) => id.slice(0, -'.one'.length) as PluralBase)
    expect(bases.length).toBeGreaterThan(5)
    for (const base of bases) {
      for (const [i, n] of [1, 2, 5, 11, 21, 22, 25].entries()) expect(at(base)[i], base).toContain(String(n))
      expect(new Set([1, 2, 5].map((n) => tn(base, n, { names: 'x' }).replace(/\d+/, ''))).size, base).toBe(3)
    }
  })
})

describe('labels', () => {
  test('the recommended block and marks read right', () => {
    expect(t('settings.reco.mark', { value: 'Quality' })).toBe('recommended: Quality')
    i18n.setLang('fr')
    expect(t('settings.reco.mark', { value: 'Qualité' })).toBe('recommandé\u00a0: Qualité')
    expect(t('settings.reco.title')).toBe('Recommandé pour votre PC')
    expect(t('play.reco.apply')).toBe('Appliquer les réglages recommandés')
  })

  // One word for the advice in each language (as the PC Setup notices and the game's own recommendation say it), and
  // the language's usual form of address: vous in French, tú in Spanish, você in Portuguese, Sie in German, вы in
  // Russian.
  test.each([
    ['en', 'Recommended for your PC', 'Recommended settings ✓'],
    ['fr', 'Recommandé pour votre PC', 'Réglages recommandés ✓'],
    ['es', 'Recomendado para tu PC', 'Ajustes recomendados ✓'],
    ['pt', 'Recomendado para o seu PC', 'Configurações recomendadas ✓'],
    ['de', 'Empfohlen für Ihren PC', 'Empfohlene Einstellungen ✓'],
    ['ru', 'Рекомендуется для вашего ПК', 'Рекомендуемые настройки ✓'],
  ] as const)('%s: the Settings block and the Play line name the advice alike', (lang, title, applied) => {
    i18n.setLang(lang)
    expect(t('settings.reco.title')).toBe(title)
    expect(t('play.reco.applied')).toBe(applied)
  })

  test('American spelling', () => {
    expect(t('settings.paths.theme.hint')).toBe('Colors of the PLAY button and highlights')
    expect(t('setup.files.cancelled')).toBe('The check was canceled.')
  })

  test('a copy of Mandy 2’s saves is named by its date', () => {
    expect(t('setup.saves.copy', { when: '12/5/26' })).toBe('Mandy 2, copy of 12/5/26')
    i18n.setLang('fr')
    expect(t('setup.saves.copy', { when: '05/12/2026' })).toBe('Mandy 2, copie du 05/12/2026')
  })
})
