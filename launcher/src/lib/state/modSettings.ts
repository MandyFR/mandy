import type { ModSetting } from '../backend/types'

/** How a setting is shown: what its value looks like says it, as an .ini file does not. */
export type SettingKind = 'switch' | 'number' | 'text'

const PAIRS: readonly (readonly [string, string])[] = [
  ['true', 'false'],
  ['yes', 'no'],
  ['on', 'off'],
  ['enabled', 'disabled'],
]

/** 1 and 0 are also numbers: they are a switch where the name asks a question. */
const ASKS =
  /^(b[A-Z]|is[A-Z_]|has[A-Z_]|use|enable|disable|show|hide|allow|auto|invert|draw|debug|log)|(enabled?|disabled|active|visible)$/i

const pairOf = (value: string): readonly [string, string] | undefined =>
  PAIRS.find((pair) => pair.includes(value.toLowerCase()))

export function kindOf(setting: ModSetting): SettingKind {
  if (pairOf(setting.value)) return 'switch'
  if (/^[01]$/.test(setting.value) && ASKS.test(setting.key)) return 'switch'
  return /^-?\d+(\.\d+)?$/.test(setting.value) ? 'number' : 'text'
}

export const isOn = (value: string): boolean => value === '1' || pairOf(value)?.[0] === value.toLowerCase()

/** The value of the other side of the switch, written as the file writes this one: False for True, OFF for ON. */
export function switched(value: string): string {
  const pair = pairOf(value)
  if (!pair) return value === '1' ? '0' : '1'
  const other = pair[isOn(value) ? 1 : 0]
  if (value.length > 1 && value === value.toUpperCase()) return other.toUpperCase()
  return value.charAt(0) === value.charAt(0).toUpperCase() ? other.charAt(0).toUpperCase() + other.slice(1) : other
}

/** Whether what was typed can be a number of the file: with a point, as it is written there. */
export const isNumber = (text: string): boolean => /^-?\d+(\.\d+)?$/.test(text)
