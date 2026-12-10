import fr from './i18n/fr.json'

/** The launcher's language: French when Windows (the webview) is in French, English otherwise. */
export const lang: 'fr' | 'en' = (navigator.language || '').toLowerCase().startsWith('fr') ? 'fr' : 'en'

const table: Record<string, string> = lang === 'fr' ? (fr as Record<string, string>) : {}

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
