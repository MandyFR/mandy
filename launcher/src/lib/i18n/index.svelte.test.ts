import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import {
  createI18n,
  i18n as realI18n,
  LANGS,
  LOCALES,
  pickLanguage,
  readStoredLanguage,
  t as realT,
} from './index.svelte'

const tables = {
  en: {
    'test.apples.one': '{n} apple',
    'test.apples.other': '{n} apples',
    'test.count': '{n} items',
    'test.keep': '{x} and {n}',
    'test.only_en': 'Only English',
    'test.shared': 'Shared EN',
    'test.sheep.other': '{n} sheep',
  },
  fr: {
    'test.apples.one': '{n} pomme',
    'test.apples.other': '{n} pommes',
    'test.count': '{n} éléments',
    'test.shared': 'Partagé FR',
  },
  de: {},
  es: {},
  pt: {},
  ru: {
    'test.apples.one': '{n} яблоко',
    'test.apples.few': '{n} яблока',
    'test.apples.many': '{n} яблок',
    'test.apples.other': '{n} яблока',
  },
}
const backendTables = { fr: { 'Raw label': 'Libellé brut', 'Done in {n} s': 'Fini en {n} s' } }

function make() {
  return createI18n(tables, backendTables)
}

beforeEach(() => {
  localStorage.clear()
  document.documentElement.lang = ''
})
afterEach(() => {
  vi.restoreAllMocks()
})

describe('constants', () => {
  test('languages and locales', () => {
    expect(LANGS).toEqual(['en', 'fr', 'de', 'es', 'pt', 'ru'])
    expect(LOCALES).toEqual({ en: 'en-US', fr: 'fr-FR', es: 'es-ES', pt: 'pt-BR', de: 'de-DE', ru: 'ru-RU' })
  })
})

describe('on a Mac', () => {
  const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)'
  const fixture = {
    ...tables,
    en: {
      'test.up': 'DLSS',
      'test.up.mac': 'MetalFX',
      'test.pc': 'Your PC, this PC: PCIe, {n} PC',
      'test.plain': 'Off',
    },
    fr: { 'test.up': 'Le DLSS', 'test.pc': 'Ton PC' },
    ru: { 'test.pc': 'Ваш ПК' },
  }

  test('a text made for it is said there, and any other calls it a Mac', () => {
    const { i18n, t } = createI18n(fixture)
    expect([t('test.up'), t('test.pc', { n: 2 })]).toEqual(['DLSS', 'Your PC, this PC: PCIe, 2 PC'])
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(MAC)
    expect([t('test.up'), t('test.pc', { n: 2 }), t('test.plain')]).toEqual([
      'MetalFX',
      'Your Mac, this Mac: PCIe, 2 Mac',
      'Off',
    ])
    i18n.setLang('fr')
    // (The language's own table is asked first; every language has the Mac's texts: scripts/check_i18n.py.)
    expect([t('test.up'), t('test.pc')]).toEqual(['MetalFX', 'Ton Mac'])
    i18n.setLang('ru')
    expect(t('test.pc')).toBe('Ваш Mac')
  })
})

describe('t', () => {
  test('follows the language live', () => {
    const stop = $effect.root(() => {
      const shown = $derived(realT('nav.play'))
      const read = () => shown
      realI18n.setLang('en')
      flushSync()
      expect(read()).toBe('Play')
      realI18n.setLang('fr')
      flushSync()
      expect(read()).toBe('Jouer')
      realI18n.setLang('en')
    })
    stop()
  })

  test('an id missing in fr falls back to en', () => {
    const { i18n, t } = make()
    i18n.setLang('fr')
    expect(t('test.only_en')).toBe('Only English')
    expect(t('test.shared')).toBe('Partagé FR')
  })

  test('an id missing everywhere shows the id', () => {
    const { t } = make()
    expect(t('test.nope')).toBe('test.nope')
  })

  test('placeholders are filled, unknown ones kept', () => {
    const { t } = make()
    expect(t('test.count', { n: 3 })).toBe('3 items')
    expect(t('test.keep', { n: 2 })).toBe('{x} and 2')
    expect(t('test.keep')).toBe('{x} and {n}')
  })

  test('values inserted are not interpreted again', () => {
    const { t } = make()
    expect(t('test.keep', { n: '{x}', x: 'a' })).toBe('a and {x}')
  })

  test('a Svelte effect sees a switch made through a fresh instance', () => {
    const { i18n, t } = make()
    const seen: string[] = []
    const stop = $effect.root(() => {
      $effect(() => {
        seen.push(t('test.shared'))
      })
    })
    flushSync()
    i18n.setLang('fr')
    flushSync()
    stop()
    expect(seen).toEqual(['Shared EN', 'Partagé FR'])
  })
})

describe('tn', () => {
  test('en: 1 is one, 2 is other', () => {
    const { tn } = make()
    expect(tn('test.apples', 1)).toBe('1 apple')
    expect(tn('test.apples', 2)).toBe('2 apples')
  })

  test('fr: 0 and 1 are one', () => {
    const { i18n, tn } = make()
    i18n.setLang('fr')
    expect(tn('test.apples', 0)).toBe('0 pomme')
    expect(tn('test.apples', 1)).toBe('1 pomme')
    expect(tn('test.apples', 2)).toBe('2 pommes')
  })

  test.each([
    [0, '0 яблок'],
    [1, '1 яблоко'],
    [2, '2 яблока'],
    [5, '5 яблок'],
    [11, '11 яблок'],
    [21, '21 яблоко'],
    [22, '22 яблока'],
    [25, '25 яблок'],
    [111, '111 яблок'],
    [1.5, '1,5 яблока'],
  ])('ru: %d takes its own form (one, few, many, other)', (count, text) => {
    const { i18n, tn } = make()
    i18n.setLang('ru')
    expect(tn('test.apples', count)).toBe(text)
  })

  test('a category without a form falls back to other, and {n} uses the locale format', () => {
    const { i18n, tn } = make()
    i18n.setLang('fr')
    expect(tn('test.apples', 1e6)).toBe(`${new Intl.NumberFormat('fr-FR').format(1e6)} pommes`)
    expect(tn('test.apples', 1e6)).not.toBe('1000000 pommes')
  })

  test('a language lacking the plural falls back to the en forms', () => {
    const { i18n, tn } = make()
    i18n.setLang('de')
    expect(tn('test.apples', 1)).toBe('1 apple')
    expect(tn('test.apples', 1234)).toBe('1.234 apples')
  })

  test('a base with only other works for every count', () => {
    const { tn } = make()
    expect(tn('test.sheep', 1)).toBe('1 sheep')
  })

  test('an explicit n value is not overridden', () => {
    const { tn } = make()
    expect(tn('test.apples', 3, { n: 'three' })).toBe('three apples')
  })
})

describe('tId', () => {
  test('falls back to the backend text', () => {
    const { tId } = make()
    expect(tId('setting.nope.label', 'Raw label')).toBe('Raw label')
    expect(tId('setting.nope.label', 'Raw {n}', { n: 4 })).toBe('Raw 4')
  })

  test('uses the table when the id exists', () => {
    const { i18n, tId } = make()
    i18n.setLang('fr')
    expect(tId('test.shared', 'x')).toBe('Partagé FR')
    expect(tId('test.only_en', 'x')).toBe('Only English')
  })
})

describe('tBackend', () => {
  test('translates known backend text, else the english with values filled', () => {
    const { i18n, tBackend } = make()
    expect(tBackend('Raw label')).toBe('Raw label')
    i18n.setLang('fr')
    expect(tBackend('Raw label')).toBe('Libellé brut')
    expect(tBackend('Done in {n} s', { n: 5 })).toBe('Fini en 5 s')
    expect(tBackend('Unknown {n}', { n: 5 })).toBe('Unknown 5')
    i18n.setLang('de')
    expect(tBackend('Raw label')).toBe('Raw label')
  })

  test('works without backend tables', () => {
    const { tBackend } = createI18n(tables)
    expect(tBackend('Hello {n}', { n: 1 })).toBe('Hello 1')
  })
})

describe('setLang', () => {
  test('sets the html lang and the stored language', () => {
    const { i18n } = make()
    i18n.setLang('pt')
    expect(i18n.lang).toBe('pt')
    expect(document.documentElement.lang).toBe('pt')
    expect(localStorage.getItem('mandy.language')).toBe('pt')
    expect(readStoredLanguage()).toBe('pt')
  })

  test('does not throw when the storage is unavailable', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('denied')
    })
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('denied')
    })
    const { i18n } = make()
    expect(() => i18n.setLang('de')).not.toThrow()
    expect(i18n.lang).toBe('de')
    expect(readStoredLanguage()).toBe('')
  })

  test('starts in English', () => {
    expect(make().i18n.lang).toBe('en')
  })
})

describe('pickLanguage', () => {
  test('setting first, then the system list, then en', () => {
    expect(pickLanguage('', ['de-AT'])).toBe('de')
    expect(pickLanguage('', ['ja-JP'])).toBe('en')
    expect(pickLanguage('pt', [])).toBe('pt')
    expect(pickLanguage('xx', ['fr'])).toBe('fr')
    expect(pickLanguage('', ['ja-JP', 'es-MX', 'fr'])).toBe('es')
    expect(pickLanguage('', ['PT-br'])).toBe('pt')
    expect(pickLanguage('', ['ru-RU', 'en-US'])).toBe('ru')
    expect(pickLanguage('ru', ['fr'])).toBe('ru')
    expect(pickLanguage('', [])).toBe('en')
  })
})

describe('real tables', () => {
  test('the shell ids exist in every language', () => {
    for (const lang of LANGS) {
      realI18n.setLang(lang)
      expect(realT('nav.setup')).not.toBe('nav.setup')
    }
    realI18n.setLang('fr')
    expect(realT('nav.setup')).toBe('Configuration PC')
    realI18n.setLang('en')
  })
})
