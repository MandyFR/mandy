// Pure readers for the backend's `process-status` message (process.rs: the precompile contract written under PLAY).
// The backend builds exactly four shapes: "@pipelines <s>" / "@shaders <s>" (seconds left), "@note <line>", "" (the
// preparation ended) and any other text. It never forwards the "@progress ..." lines (they feed the bar only).

export type NoteId = 'first_start' | 'list_made' | 'made_again' | 'other_process' | 'made_before' | 'met_while_playing'

export type StatusMessage =
  | { type: 'phase'; phase: 'shaders' | 'pipelines'; secondsLeft: number }
  | { type: 'note'; note: NoteId | null; text: string }
  | { type: 'ended' }
  | { type: 'text'; text: string }

/**
 * The first start's own lines, in the order of `first_start_note` in process.rs (a contract test pins both lists).
 * Keep the insertion order: it is the order of the Rust array.
 */
export const NOTE_PREFIXES: Record<NoteId, string> = {
  first_start: 'First start with this pipeline list',
  list_made: 'The pipeline list is made',
  made_again: "The pipeline list's precompile",
  other_process: 'Another first start is making',
  made_before: 'pipelines: the list was made before',
  met_while_playing: 'pipelines: the game met pipelines while playing',
}

const NOTE_IDS = Object.keys(NOTE_PREFIXES) as NoteId[]

/** The note a first-start line is, by its prefix (the backend trims the line before it matches), or null. */
export function parseNote(text: string): NoteId | null {
  const line = text.trim()
  return NOTE_IDS.find((id) => line.startsWith(NOTE_PREFIXES[id])) ?? null
}

const PHASE = /^@(pipelines|shaders) (\d+)$/
const NOTE_MESSAGE = /^@note (.*)$/s

export function parseStatusMessage(message: string): StatusMessage {
  const trimmed = message.trim()
  if (trimmed === '') return { type: 'ended' }
  const phase = PHASE.exec(trimmed)
  if (phase) {
    const [, name, seconds] = phase
    if (name === 'pipelines' || name === 'shaders') {
      return { type: 'phase', phase: name, secondsLeft: Number(seconds) }
    }
  }
  const note = NOTE_MESSAGE.exec(trimmed)
  if (note) {
    const text = (note[1] ?? '').trim()
    return { type: 'note', note: parseNote(text), text }
  }
  return { type: 'text', text: message }
}

/** How a shader preparation (Compile only, PC SETUP's Compile now) ended with the pipeline list left unmade. */
export type ShadersEnd = 'failed' | 'last_try' | 'rests' | 'stopped' | 'gave_up' | 'not_started'

/**
 * The end messages of a shader preparation whose first start left the pipeline list unmade, as process.rs says them
 * (`Unmade::message`; a contract test pins both). Its process exits well all the same, so the run is not a failed one.
 */
export const SHADERS_ENDS: Record<ShadersEnd, string> = {
  failed: "Prepare Shaders ended: the pipeline list's precompile failed",
  last_try:
    "Prepare Shaders ended: the pipeline list's precompile failed for the second time; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
  rests:
    "Prepare Shaders ended: the pipeline list's precompile failed; the next start does not try it again, a later one does",
  stopped: "Prepare Shaders ended: the pipeline list's precompile was stopped",
  gave_up:
    "Prepare Shaders ended: the pipeline list's precompile failed twice on this PC; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
  not_started: "Prepare Shaders ended: the pipeline list's precompile could not start",
}

/** How a shader preparation's end message says the list was left unmade; null for any other end. */
export function parseShadersEnd(message: string): ShadersEnd | null {
  const text = message.trim()
  return (Object.keys(SHADERS_ENDS) as ShadersEnd[]).find((end) => SHADERS_ENDS[end] === text) ?? null
}
