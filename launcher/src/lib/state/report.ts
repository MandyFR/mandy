import type { BugReport, MyReport } from '../backend/types'

/** The most the relay takes of it (tools/live-count, "Bug reports"; report.rs cuts there too). */
export const MAX_SAID = 900

/** What the player typed, as it is sent: `plain` in report.rs, so the preview shows the very text. */
export function written(text: string, lines: boolean): string {
  return text
    .replace(/\r\n?/g, '\n')
    .replace(
      lines
        ? /(?!\n)[\p{Cc}\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu
        : /[\p{Cc}\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu,
      ' ',
    )
    .replaceAll('`', "'")
    .trim()
}

/** The report to read, each field under the name it is sent with (`text` in report.rs, which saves it so). */
export function reportText(report: BugReport, said: string): string {
  const fields: [string, string][] = [
    ['v', report.v],
    ['bug', report.bug],
    ['title', report.title],
    ['said', written(said, true)],
    ['pc', report.pc],
    ['log', report.log],
  ]
  return fields
    .filter(([, text]) => text !== '')
    .map(([name, text]) => `${name}:${text.includes('\n') ? '\n' : ' '}${text}\n`)
    .join('')
}

export interface Piece {
  kind: 'text' | 'bold' | 'code'
  text: string
}

/** An answer of the team in pieces to show: it is written for Discord, of which only `**bold**` and `code` are used. */
export function pieces(answer: string): Piece[] {
  const found: Piece[] = []
  for (const part of answer.split(/(\*\*[^*\n]+\*\*|`[^`\n]+`)/)) {
    if (/^\*\*.+\*\*$/.test(part)) found.push({ kind: 'bold', text: part.slice(2, -2) })
    else if (/^`.+`$/.test(part)) found.push({ kind: 'code', text: part.slice(1, -1) })
    else if (part) found.push({ kind: 'text', text: part })
  }
  return found
}

/** `2.2.6` is older than `2.2.10`. */
function older(version: string, than: string): boolean {
  const [a, b] = [version, than].map((text) => text.split('.').map(Number)) as [number[], number[]]
  const at = a.findIndex((part, i) => part !== b[i])
  return at >= 0 && a[at]! < (b[at] ?? 0)
}

/**
 * Whether the player can add to it: with the key it came with, and not where it is fixed in a later version than `version`,
 * the one they have (empty while it is not known).
 */
export function canWriteBack({ key, state, version: fixedIn }: MyReport, version: string): boolean {
  return key !== '' && (state !== 'fixed' || (version !== '' && fixedIn !== '' && !older(version, fixedIn)))
}

/** So long after it was sent a report is offered to go on with. */
const RECENT = 14 * 24 * 3600
const OFFERED = 3

/** The reports a new one may belong to, `bug`'s own first, then the newest. */
export function toGoOnWith(mine: MyReport[], bug: string, version: string, now: number): MyReport[] {
  const same = (one: MyReport) => Number(bug !== '' && bug !== 'manual' && one.bug === bug)
  return mine
    .filter((one) => canWriteBack(one, version) && now - one.sentAt < RECENT)
    .sort((a, b) => same(b) - same(a) || b.sentAt - a.sentAt)
    .slice(0, OFFERED)
}
