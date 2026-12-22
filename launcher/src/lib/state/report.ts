import type { BugReport } from '../backend/types'

/** The most the relay takes of each (tools/live-count, "Bug reports"; report.rs cuts there too). */
export const MAX_SAID = 900
export const MAX_REPLY = 40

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
export function reportText(report: BugReport, said: string, reply: string): string {
  const fields: [string, string][] = [
    ['v', report.v],
    ['bug', report.bug],
    ['title', report.title],
    ['said', written(said, true)],
    ['reply', written(reply, false)],
    ['pc', report.pc],
    ['log', report.log],
  ]
  return fields
    .filter(([, text]) => text !== '')
    .map(([name, text]) => `${name}:${text.includes('\n') ? '\n' : ' '}${text}\n`)
    .join('')
}
