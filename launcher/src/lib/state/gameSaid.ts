import { t } from '../i18n/index.svelte'

// The starts the game refuses end on one line for the player, always in English (leonida-gpu `refusal.rs`, leonida
// `known_build.rs`). Those are said again in the player's language; any other line is shown as the game wrote it.

const CARD =
  /^the graphics card of this PC cannot run the game: (.+?)\. Update the graphics driver first.* This PC: (.+)\.$/s
const OTHER_BUILD = /^the game in this folder is version (\S+), and only version (\S+) /
const CHANGED_FILE = /^(.+?) is not the file of version (\S+): /
const UNKNOWN_BUILD = /^(.+?) is not the one of version (\S+) /

/** What the card lacks, as `refusal.rs` names it. */
function lacks(what: string): string {
  const device = /^it gave no DirectX 12 device(?: (\(.+\)))?$/s.exec(what)
  if (device) return [t('said.card.no_device'), device[1]].filter(Boolean).join(' ')
  if (what.startsWith('its driver is too old')) return t('said.card.old_driver')
  if (what.startsWith('it has no DirectX 12 ')) return t('said.card.no_dx12')
  if (what.startsWith('it has no DirectX ray tracing')) return t('said.card.no_rt')
  const feature = /^it has no (.+)$/s.exec(what)
  return feature ? t('said.card.no_feature', { feature: feature[1] ?? '' }) : what
}

/** "RTX 3060, driver 591.44; UHD 630, driver not known", in the language. */
function cards(list: string): string {
  if (list === 'no graphics card was found') return t('said.card.none')
  return list
    .split('; ')
    .map((one) => {
      const [, card = one, driver] = /^(.+), driver (.+)$/.exec(one) ?? []
      return driver && driver !== 'not known' ? t('said.card.driver', { card, driver }) : card
    })
    .join(' · ')
}

/** Whether the line says the game folder holds another version of the game: another folder mends it. */
export function wrongBuild(line: string | undefined): boolean {
  return line !== undefined && [OTHER_BUILD, CHANGED_FILE, UNKNOWN_BUILD].some((form) => form.test(line))
}

/** What the game gave up with, in the player's language when it is one of its known lines. */
export function gameSaid(line: string): string {
  const card = CARD.exec(line)
  if (card) return t('said.card', { what: lacks(card[1] ?? ''), cards: cards(card[2] ?? '') })
  const other = OTHER_BUILD.exec(line)
  if (other) return t('said.build.other', { found: other[1] ?? '', version: other[2] ?? '' })
  const changed = CHANGED_FILE.exec(line)
  if (changed) return t('said.build.changed', { file: changed[1] ?? '', version: changed[2] ?? '' })
  const unknown = UNKNOWN_BUILD.exec(line)
  if (unknown) return t('said.build.unknown', { file: unknown[1] ?? '', version: unknown[2] ?? '' })
  return t('said.line', { line: /[.!?…]$/.test(line) ? line : `${line}.` })
}
