import { afterEach, expect, test } from 'vitest'
import { LANGS, LOCALES, i18n } from '../i18n/index.svelte'
import { playtimeLabel } from './playtime'

afterEach(() => i18n.setLang('en'))

test('partial minutes are left out, and whole hours and minutes are written in every language', () => {
  for (const value of [null, -1, 0, 59, NaN]) expect(playtimeLabel(value)).toBe('')
  for (const lang of LANGS) {
    i18n.setLang(lang)
    const fmt = (n: number, unit: string) =>
      new Intl.NumberFormat(LOCALES[lang], { style: 'unit', unit, unitDisplay: 'short' }).format(n)
    expect(playtimeLabel(60)).toBe(fmt(1, 'minute'))
    expect(playtimeLabel(3600)).toBe(fmt(1, 'hour'))
    expect(playtimeLabel(52379)).toBe(`${fmt(14, 'hour')} ${fmt(32, 'minute')}`)
  }
})
