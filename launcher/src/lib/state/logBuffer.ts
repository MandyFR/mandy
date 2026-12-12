// The bounded console buffer and the rule that sorts each log line (legacy appendConsoleLines / filteredLogs).

import type { LogLine, ProcessKind } from '../backend/types'

/** The console keeps this many lines; older ones fall off the front. */
export const MAX_LOG_LINES = 8000

export type LogCategory = 'launcher' | 'game' | 'shaders' | 'errors'
/** The four pills of the console. */
export type LogFilter = 'all' | 'game' | 'shaders' | 'errors'

export interface ConsoleLine extends LogLine {
  id: number
  /** Arrival time, ms since the Unix epoch. */
  at: number
  category: LogCategory
}

/** `Line.source` of the launcher's own notes (process.rs `Output::note`); the game's streams are "stdout" and "stderr". */
const LAUNCHER_SOURCE = 'launcher'

const ERROR_WORDS = /\b(error|panicked|failed|exception)\b/i
const ERROR_CODE = /\b0x[0-9a-f]{8}\b/i
const SHADER_LINE = /^(?:PROGRESS |programs\s+\d+|containers\s+\d+|DXIL\s+|replaced\s+\d+)/i

/** Errors first, then shaders (the shaders process, or its progress lines), then the launcher's notes, else the game. */
export function categorize(line: LogLine, kind: ProcessKind | null): LogCategory {
  if (ERROR_WORDS.test(line.text) || ERROR_CODE.test(line.text)) return 'errors'
  if (kind === 'shaders' || SHADER_LINE.test(line.text)) return 'shaders'
  if (line.source === LAUNCHER_SOURCE) return 'launcher'
  return 'game'
}

/** `buffer` then `added`, the last `max` items only. Always a new array; the inputs are left alone. */
export function appendCapped<T>(buffer: readonly T[], added: readonly T[], max: number): T[] {
  if (max <= 0) return []
  if (added.length >= max) return added.slice(added.length - max)
  const keep = Math.max(0, max - added.length)
  const start = Math.max(0, buffer.length - keep)
  return [...buffer.slice(start), ...added]
}
