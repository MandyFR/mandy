import de from './locales/de.json'
import en from './locales/en.json'
import es from './locales/es.json'
import fr from './locales/fr.json'
import pt from './locales/pt.json'
import ru from './locales/ru.json'
import deBackend from './locales/de.backend.json'
import esBackend from './locales/es.backend.json'
import frBackend from './locales/fr.backend.json'
import ptBackend from './locales/pt.backend.json'
import ruBackend from './locales/ru.backend.json'
import { onMac } from '../util'

/** A language of the launcher's window; English is the source of the message ids. */
export type Lang = 'en' | 'fr' | 'de' | 'es' | 'pt' | 'ru'

export const LANGS: readonly Lang[] = ['en', 'fr', 'de', 'es', 'pt', 'ru']

/** The locale numbers, plurals and dates are written in, per language. */
export const LOCALES: Record<Lang, string> = {
  en: 'en-US',
  fr: 'fr-FR',
  es: 'es-ES',
  pt: 'pt-BR',
  de: 'de-DE',
  ru: 'ru-RU',
}

/** The ids of the interface texts: en.json is their source. */
export type MessageId = keyof typeof en

/** The base of a plural family: `x` for `x.one` / `x.other` (and `x.few` / `x.many` where a language has them: Russian). */
export type PluralBase = { [K in MessageId]: K extends `${infer B}.other` ? B : never }[MessageId]

export type Values = Record<string, string | number>

export type Messages = Readonly<Record<string, string>>

/** Where the window keeps the language between starts, read by App before the first render. */
export const LANGUAGE_KEY = 'mandy.language'

function isLang(value: unknown): value is Lang {
  return typeof value === 'string' && (LANGS as readonly string[]).includes(value)
}

/** The stored language ("" when there is none or the storage is unavailable). */
export function readStoredLanguage(): string {
  try {
    return localStorage.getItem(LANGUAGE_KEY) ?? ''
  } catch {
    return ''
  }
}

function storeLanguage(lang: Lang): void {
  try {
    localStorage.setItem(LANGUAGE_KEY, lang)
  } catch {
    // The storage can be unavailable: the language still applies for this page load.
  }
}

/**
 * The language a Language setting shows: the one it names, else the first language of the system's list the launcher
 * has (de-AT gives de), else English.
 */
export function pickLanguage(setting: string, system: readonly string[]): Lang {
  if (isLang(setting)) return setting
  for (const tag of system) {
    const primary = tag.toLowerCase().split(/[-_]/)[0]
    if (isLang(primary)) return primary
  }
  return 'en'
}

/** What ends the id of a text that is another one on a Mac: `x.mac` is said there for `x`. */
const OF_A_MAC = '.mac'

/** Any other text says "Mac" there where it says "PC" ("ПК" in Russian). */
const A_PC = /(?<![\p{L}\p{N}_])(?:PC|ПК)(?![\p{L}\p{N}_])/gu

/** Replaces `{name}` for the names present in `values` only, in one pass (inserted text is not read again). */
function fill(text: string, values?: Values): string {
  if (!values) return text
  return text.replace(/\{(\w+)\}/g, (whole, name: string) =>
    Object.prototype.hasOwnProperty.call(values, name) ? String(values[name]) : whole,
  )
}

class Language {
  lang = $state<Lang>('en')

  setLang(lang: Lang): void {
    this.lang = lang
    document.documentElement.lang = lang
    storeLanguage(lang)
  }
}

/**
 * Builds the translation functions over a set of tables. The app uses the instance built over the locale files
 * (exported below); tests build their own over fixture tables.
 */
export function createI18n<Id extends string = string, Base extends string = string>(
  tables: Record<Lang, Messages>,
  backendTables: Partial<Record<Lang, Messages>> = {},
) {
  const state = new Language()
  const i18n: { readonly lang: Lang; setLang(lang: Lang): void } = {
    get lang() {
      return state.lang
    },
    setLang: (lang) => state.setLang(lang),
  }

  const textOf = (id: string): string | undefined => {
    const own = Object.hasOwn(tables[state.lang], id) ? tables[state.lang][id] : undefined
    return own ?? (Object.hasOwn(tables.en, id) ? tables.en[id] : undefined)
  }

  const lookup = (id: string): string | undefined =>
    onMac() ? (textOf(id + OF_A_MAC) ?? textOf(id)?.replace(A_PC, 'Mac')) : textOf(id)

  /** The text of an id in the current language, else in English, else the id itself. */
  function t(id: Id, values?: Values): string {
    return fill(lookup(id) ?? id, values)
  }

  /** The plural form of a family for `count`; `{n}` is the count in the language's number format. */
  function tn(base: Base, count: number, values?: Values): string {
    const lang = state.lang
    const locale = LOCALES[lang]
    const category = new Intl.PluralRules(locale).select(count)
    const text = lookup(`${base}.${category}`) ?? lookup(`${base}.other`) ?? `${base}.other`
    return fill(text, { n: new Intl.NumberFormat(locale).format(count), ...values })
  }

  /** A text whose id is built from backend keys: the table's text, else the backend's own `fallback`. */
  function tId(id: string, fallback: string, values?: Values): string {
    return fill(lookup(id) ?? fallback, values)
  }

  /** A text written by the backend (English): translated when `<lang>.backend.json` has it. */
  function tBackend(english: string, values?: Values): string {
    const table = backendTables[state.lang]
    const text = table && Object.hasOwn(table, english) ? table[english] : undefined
    return fill(text ?? english, values)
  }

  return { i18n, t, tn, tId, tBackend }
}

export const { i18n, t, tn, tId, tBackend } = createI18n<MessageId, PluralBase>(
  { en, fr, de, es, pt, ru },
  { fr: frBackend, de: deBackend, es: esBackend, pt: ptBackend, ru: ruBackend },
)
