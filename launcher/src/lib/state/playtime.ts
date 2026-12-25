import { LOCALES, i18n } from '../i18n/index.svelte'

/** The time played in whole hours and minutes ("14 hr 32 min"); empty under a minute, or when it is not known. */
export function playtimeLabel(seconds: number | null): string {
  if (seconds === null || !Number.isSafeInteger(seconds) || seconds < 60) return ''
  const minutes = Math.floor(seconds / 60)
  const unit = (value: number, name: 'hour' | 'minute') =>
    new Intl.NumberFormat(LOCALES[i18n.lang], { style: 'unit', unit: name, unitDisplay: 'short' }).format(value)
  const parts = []
  if (minutes >= 60) parts.push(unit(Math.floor(minutes / 60), 'hour'))
  if (minutes % 60) parts.push(unit(minutes % 60, 'minute'))
  return parts.join(' ')
}
