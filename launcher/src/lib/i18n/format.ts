import { i18n, LOCALES, t, type Lang } from './index.svelte'

function numberFormat(options?: Intl.NumberFormatOptions): Intl.NumberFormat {
  return new Intl.NumberFormat(LOCALES[i18n.lang], options)
}

/** A count in the language's number format (1,234 / 1 234 / 1.234). */
export function formatCount(n: number): string {
  return numberFormat().format(n)
}

/** The byte units of the languages that do not write them in Latin letters. */
const BYTE_UNITS: Partial<Record<Lang, readonly [string, string, string, string]>> = { ru: ['Б', 'КиБ', 'МиБ', 'ГиБ'] }

/** Bytes in B, KiB, MiB or GiB, one decimal at most, the decimal mark of the language. */
export function formatBytes(bytes: number): string {
  const [b, kib, mib, gib] = BYTE_UNITS[i18n.lang] ?? ['B', 'KiB', 'MiB', 'GiB']
  const one = { maximumFractionDigits: 1 }
  if (bytes >= 1024 ** 3) return `${numberFormat(one).format(bytes / 1024 ** 3)} ${gib}`
  if (bytes >= 1024 ** 2) return `${numberFormat(one).format(bytes / 1024 ** 2)} ${mib}`
  if (bytes >= 1024) return `${numberFormat({ maximumFractionDigits: 0 }).format(bytes / 1024)} ${kib}`
  return `${bytes} ${b}`
}

/** The time left, roughly: "about 1 h 5 min", "about 2 min", "about 30 s". */
export function formatLeft(secs: number): string {
  if (secs >= 3600) {
    return t('time.about_h_min', { n: Math.floor(secs / 3600), m: Math.floor((secs % 3600) / 60) })
  }
  if (secs >= 60) return t('time.about_min', { n: Math.ceil(secs / 60) })
  return t('time.about_s', { n: Math.max(1, secs) })
}

/** A time span in the language's own short units: "4 sec", "14 min", "1 hr 5 min" (seconds stay under a minute's worth). */
export function formatSpan(secs: number): string {
  const total = Math.max(0, Math.round(Number.isFinite(secs) ? secs : 0))
  const unit = (n: number, name: 'hour' | 'minute' | 'second') =>
    new Intl.NumberFormat(LOCALES[i18n.lang], { style: 'unit', unit: name, unitDisplay: 'short' }).format(n)
  const hours = Math.floor(total / 3600)
  const mins = Math.floor((total % 3600) / 60)
  const rest = total % 60
  const parts: string[] = []
  if (hours > 0) parts.push(unit(hours, 'hour'))
  if (mins > 0) parts.push(unit(mins, 'minute'))
  // Seconds only when under an hour: an hour and some seconds is an hour.
  if (hours === 0 && (rest > 0 || parts.length === 0)) parts.push(unit(rest, 'second'))
  return parts.join(' ')
}

/** How long ago a Unix time (in seconds) was: "2 hours ago", "yesterday", "now" (under a minute, or in the future). */
export function formatAgo(unix: number, nowMs: number = Date.now()): string {
  const secs = Math.max(0, Math.floor(nowMs / 1000 - unix))
  const rtf = new Intl.RelativeTimeFormat(LOCALES[i18n.lang], { numeric: 'auto' })
  if (secs < 60) return rtf.format(0, 'second')
  if (secs < 3600) return rtf.format(-Math.floor(secs / 60), 'minute')
  if (secs < 86400) return rtf.format(-Math.floor(secs / 3600), 'hour')
  return rtf.format(-Math.floor(secs / 86400), 'day')
}

/** A day written `2026-12-25`, short and without its year (Dec 25 / 25 déc.). */
export function formatDay(day: string): string {
  const date = new Date(`${day}T12:00:00`)
  return new Intl.DateTimeFormat(LOCALES[i18n.lang], { day: 'numeric', month: 'short' }).format(date)
}
