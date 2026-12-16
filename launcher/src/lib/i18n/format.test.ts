import { afterEach, describe, expect, test } from 'vitest'
import { formatAgo, formatBytes, formatCount, formatLeft, formatSpan } from './format'
import { i18n } from './index.svelte'

afterEach(() => i18n.setLang('en'))

describe('formatLeft', () => {
  test('en', () => {
    expect(formatLeft(3700)).toBe('about 1 h 1 min')
    expect(formatLeft(7325)).toBe('about 2 h 2 min')
    expect(formatLeft(3600)).toBe('about 1 h 0 min')
    expect(formatLeft(61)).toBe('about 2 min')
    expect(formatLeft(60)).toBe('about 1 min')
    expect(formatLeft(59)).toBe('about 59 s')
    expect(formatLeft(0)).toBe('about 1 s')
    expect(formatLeft(-5)).toBe('about 1 s')
  })

  test('fr', () => {
    i18n.setLang('fr')
    expect(formatLeft(3700)).toBe('environ 1 h 1 min')
    expect(formatLeft(30)).toBe('environ 30 s')
  })
})

describe('formatCount', () => {
  test('follows the language', () => {
    expect(formatCount(1234567)).toBe('1,234,567')
    i18n.setLang('de')
    expect(formatCount(1234567)).toBe('1.234.567')
    i18n.setLang('fr')
    expect(formatCount(1234567)).toBe(new Intl.NumberFormat('fr-FR').format(1234567))
  })
})

describe('formatBytes', () => {
  test('units and one decimal at most', () => {
    expect(formatBytes(0)).toBe('0 B')
    expect(formatBytes(1023)).toBe('1,023 B'.replace(',', ''))
    expect(formatBytes(1024)).toBe('1 KiB')
    expect(formatBytes(1536)).toBe('2 KiB')
    expect(formatBytes(1024 ** 2)).toBe('1 MiB')
    expect(formatBytes(1.5 * 1024 ** 2)).toBe('1.5 MiB')
    expect(formatBytes(3.25 * 1024 ** 3)).toBe('3.3 GiB')
  })

  test('decimal mark follows the language', () => {
    i18n.setLang('de')
    expect(formatBytes(1.5 * 1024 ** 2)).toBe('1,5 MiB')
  })

  test('Russian writes the units in Cyrillic', () => {
    i18n.setLang('ru')
    expect(formatBytes(12)).toBe('12 Б')
    expect(formatBytes(2048)).toBe('2 КиБ')
    expect(formatBytes(1.5 * 1024 ** 2)).toBe('1,5 МиБ')
    expect(formatBytes(3 * 1024 ** 3)).toBe('3 ГиБ')
  })
})

describe('formatSpan', () => {
  test('seconds, minutes with their seconds, hours with their minutes', () => {
    expect(formatSpan(3.5)).toBe('4 sec')
    expect(formatSpan(840)).toBe('14 min')
    expect(formatSpan(95)).toBe('1 min 35 sec')
    expect(formatSpan(3900)).toBe('1 hr 5 min')
  })

  test('follows the language, and a negative or missing time reads as 0', () => {
    i18n.setLang('fr')
    expect(formatSpan(840).replace(/\s/g, ' ')).toBe('14 min')
    expect(formatSpan(-5).replace(/\s/g, ' ')).toBe('0 s')
    i18n.setLang('en')
    expect(formatSpan(Number.NaN)).toBe('0 sec')
  })
})

describe('formatAgo', () => {
  const now = Date.UTC(2026, 11, 10, 12, 0, 0)
  const ago = (secs: number) => formatAgo(now / 1000 - secs, now)

  test('now, minutes, hours, yesterday, days', () => {
    expect(ago(20)).toBe('now')
    expect(ago(5 * 60)).toBe('5 minutes ago')
    expect(ago(2 * 3600)).toBe('2 hours ago')
    expect(ago(86400)).toBe('yesterday')
    expect(ago(3 * 86400)).toBe('3 days ago')
  })

  test('follows the language, and a time in the future reads as now', () => {
    i18n.setLang('fr')
    expect(ago(2 * 3600)).toBe('il y a 2 heures')
    i18n.setLang('en')
    expect(ago(-500)).toBe('now')
  })
})
