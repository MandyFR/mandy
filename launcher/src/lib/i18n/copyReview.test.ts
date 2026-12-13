import { afterEach, describe, expect, test } from 'vitest'
import { i18n, t, tn } from './index.svelte'

// The decisions taken when the owner read the copy sheet (2026-12-11): one word for the start state, plural families
// where a count can be 1, a callout that reads right with a card name and with "this PC", clearer labels.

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

  test.each(['en', 'fr', 'de', 'es', 'pt'] as const)('%s: one minute is not worded like fourteen', (lang) => {
    i18n.setLang(lang)
    expect(tn('play.notice.after_minutes', 1)).not.toBe(tn('play.notice.after_minutes', 14))
  })

  test.each(['en', 'fr', 'de', 'es', 'pt'] as const)('%s: the "1 changed" sentence carries the number', (lang) => {
    i18n.setLang(lang)
    expect(tn('settings.summary.changed', 1)).toContain('1')
  })
})

describe('labels', () => {
  test('the callout reads right with a card and with "this PC"', () => {
    expect(t('settings.upscaling.callout.lead', { gpu: 'RTX 3090' })).toBe('Best setup for RTX 3090:')
    expect(t('settings.upscaling.callout.lead', { gpu: t('settings.upscaling.callout.this_pc') })).toBe(
      'Best setup for this PC:',
    )
    i18n.setLang('fr')
    expect(t('settings.upscaling.callout.lead', { gpu: t('settings.upscaling.callout.this_pc') })).toBe(
      'Meilleur réglage pour ce PC :',
    )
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
