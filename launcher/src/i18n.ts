import de from './i18n/de.json'
import es from './i18n/es.json'
import fr from './i18n/fr.json'
import pt from './i18n/pt.json'

/** A language of the launcher's window. English is the text in the code; the others have a table in i18n/. */
export type Lang = 'en' | 'fr' | 'es' | 'pt' | 'de'

/** The launcher's languages in the order of the Language choice, each named in its own language. */
export const LANGUAGES: [Lang, string][] = [
  ['en', 'English'],
  ['fr', 'Français'],
  ['es', 'Español'],
  ['pt', 'Português'],
  ['de', 'Deutsch'],
]

/** The locale numbers are written in, per language. */
export const LOCALES: Record<Lang, string> = { en: 'en-US', fr: 'fr-FR', es: 'es-ES', pt: 'pt-BR', de: 'de-DE' }

const TABLES: Record<Lang, Record<string, string>> = { en: {}, fr, es, pt, de }

/**
 * Where the window keeps the launcher config's `language` between starts: the table is picked when this module loads,
 * before the config is read, so the config's value reaches the window through this copy (main.ts keeps it current).
 */
const LANGUAGE_KEY = 'mandy.language'

function isLang(value: unknown): value is Lang {
  return typeof value === 'string' && Object.prototype.hasOwnProperty.call(TABLES, value)
}

/** Windows' language (the webview's) when the launcher has it, else English. */
export function systemLanguage(): Lang {
  const code = (navigator.language || '').toLowerCase().split('-')[0]
  return isLang(code) ? code : 'en'
}

/** The language a Language setting shows: the one it names, or Windows' for "" (Auto). */
export function pickLanguage(setting: string | null | undefined): Lang {
  return isLang(setting) ? setting : systemLanguage()
}

function storedSetting(): string {
  try {
    return localStorage.getItem(LANGUAGE_KEY) ?? ''
  } catch {
    return ''
  }
}

/** The launcher's language for this page load. */
export const lang: Lang = pickLanguage(storedSetting())

const table = TABLES[lang]

/**
 * Keeps the window's copy of the Language setting. True when the window shows another language than the setting
 * picks, which a reload of the window shows; false as well when the copy cannot be kept (no storage).
 */
export function rememberLanguage(setting: string): boolean {
  try {
    localStorage.setItem(LANGUAGE_KEY, setting)
    if (localStorage.getItem(LANGUAGE_KEY) !== setting) return false
  } catch {
    return false
  }
  return pickLanguage(setting) !== lang
}

/**
 * The text in the launcher's language. The English text is the key: it is returned as it is when the table has no
 * entry for it. `{name}` in the text is replaced by `values.name`.
 */
export function t(text: string, values?: Record<string, string | number>): string {
  const out = table[text] ?? text
  if (!values) return out
  return out.replace(/\{(\w+)\}/g, (whole, name: string) => (name in values ? String(values[name]) : whole))
}

/** A text that may be missing (a label from the Rust side): translated when there is one. */
export function tMaybe(text: string | null | undefined): string {
  return text ? t(text) : ''
}

document.documentElement.lang = lang
