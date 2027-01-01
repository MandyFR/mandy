// The PLAY run as an explicit state machine: the backend's `process-status` / `process-log` events and the user's
// actions go in, the next state comes out. Pure: no timers, no I/O. The emission order it follows is process.rs's
// (`start`: "Starting <kind>", then `execute`: notes, "@pipelines 0", "@<phase> <left>", "" at the end, the game's log
// lines, and one last `active: false` status with failed, reason and playedSecs).

import type { CrashReason, LogLine, ProcessKind, ProcessStatus } from '../backend/types'
import { parseStatusMessage, type NoteId } from './progress'
import { parseTelemetry } from './telemetry'

export type RunState =
  | { kind: 'ready' }
  | {
      kind: 'preparing'
      step: 'shaders' | 'pipelines'
      done: number | null
      total: number | null
      /** How much of the step's time is over, in thousandths, where the backend says it (a Mac's pipelines). */
      share?: number
      secondsLeft: number | null
      note: { note: NoteId | null; text: string } | null
    }
  | { kind: 'starting' }
  | { kind: 'playing' }
  | { kind: 'stopping' }
  | {
      kind: 'failed'
      processKind: ProcessKind
      reason: CrashReason
      message: string
      playedSecs: number | null
      /** The mods the game had loaded, when it had any. */
      mods?: string[]
      /** The mod whose code is among the calls it stopped in. */
      modAtFault?: string
      shortFile?: string
      /** The game's file that is damaged on the drive. */
      damagedFile?: string
      /** A report on it can be sent to the team. */
      reportable?: true
      /** What the game itself gave up with, when it said it. */
      said?: string
      /** Why the graphics card was lost, in DXGI's name for it. */
      removed?: string
      /** By how much that card's clocks were raised, core and memory. */
      raisedClocks?: string
      nvidiaCompiler?: true
      smoothMotion?: true
      /** The part of the graphics card's driver it crashed in. */
      driver?: string
      /** The native engine played. */
      native?: true
      /** The start was refused (by the backend, or the settings could not be saved first): the game never opened. */
      refused?: true
    }

export type RunEvent =
  | { type: 'status'; status: ProcessStatus }
  | { type: 'log'; lines: LogLine[] }
  | { type: 'start-requested' }
  | { type: 'stop-requested' }
  /** The backend refused the stop: the run goes on in `restore`, the state it had before stop-requested. */
  | { type: 'stop-refused'; restore: RunState }
  /** The start of a run of `kind` (PLAY, or a Compile only) was refused. */
  | { type: 'start-failed'; message: string; kind: 'play' | 'shaders' }
  /** The run was stopped while its settings were being saved: its start was never sent. */
  | { type: 'start-cancelled' }
  /** The player is asked something first: the start was not sent. */
  | { type: 'start-held' }
  | { type: 'dismiss' }

const CRASH_REASONS: readonly CrashReason[] = [
  'access_violation',
  'device_lost',
  'cpp_exception',
  'fail_fast',
  'internal_error',
  'no_memory',
  'damaged_memory',
  'unsupported_gpu',
  'old_processor',
  'not_responding',
  'other',
]

/** The backend's reason string as a `CrashReason`; anything unknown (or absent) is 'other'. */
export function toCrashReason(value: string | null | undefined): CrashReason {
  return CRASH_REASONS.find((reason) => reason === value) ?? 'other'
}

/** The message id of a crash notice: the shader preparation's access violation has its own advice. */
export function crashMessageId(kind: ProcessKind, reason: CrashReason): string {
  return kind === 'shaders' && reason === 'access_violation' ? 'crash.prepare.access_violation' : `crash.${reason}`
}

const PLAYING: RunState = { kind: 'playing' }
const STARTING: RunState = { kind: 'starting' }

type Preparing = Extract<RunState, { kind: 'preparing' }>

/** The note already shown by a preparing state (a phase keeps it), else null. */
function noteOf(state: RunState): Preparing['note'] {
  return state.kind === 'preparing' ? state.note : null
}

/** `next`, or `state` itself when it already shows the same progress (an unchanged status rebuilds nothing). */
function unlessSame(state: RunState, next: Preparing): RunState {
  if (state.kind !== 'preparing') return next
  const same =
    state.step === next.step &&
    state.done === next.done &&
    state.total === next.total &&
    state.share === next.share &&
    state.secondsLeft === next.secondsLeft &&
    state.note === next.note
  return same ? state : next
}

function reduceStatus(state: RunState, status: ProcessStatus): RunState {
  if (status.kind === 'profile') return state

  if (!status.active) {
    switch (state.kind) {
      case 'failed':
        // A failure still on screen is not wiped by a stray end event: only dismiss or a new start clears it.
        return state
      case 'stopping':
        return { kind: 'ready' }
      default:
        if (!status.failed) return state.kind === 'ready' ? state : { kind: 'ready' }
        return {
          kind: 'failed',
          processKind: status.kind,
          reason: toCrashReason(status.reason),
          message: status.message,
          playedSecs: status.playedSecs,
          ...(status.mods?.length ? { mods: status.mods } : {}),
          ...(status.modAtFault ? { modAtFault: status.modAtFault } : {}),
          ...(status.shortFile ? { shortFile: status.shortFile } : {}),
          ...(status.damagedFile ? { damagedFile: status.damagedFile } : {}),
          ...(status.reportable ? { reportable: true as const } : {}),
          ...(status.said ? { said: status.said } : {}),
          ...(status.removed ? { removed: status.removed } : {}),
          ...(status.raisedClocks ? { raisedClocks: status.raisedClocks } : {}),
          ...(status.nvidiaCompiler ? { nvidiaCompiler: true as const } : {}),
          ...(status.smoothMotion ? { smoothMotion: true as const } : {}),
          ...(status.driver ? { driver: status.driver } : {}),
          ...(status.native ? { native: true as const } : {}),
        }
    }
  }

  // An active status.
  if (state.kind === 'failed' || state.kind === 'stopping') return state

  const message = parseStatusMessage(status.message)

  if (message.type === 'phase') {
    return unlessSame(state, {
      kind: 'preparing',
      step: message.phase,
      done: status.done,
      total: status.total,
      ...(typeof status.share === 'number' ? { share: status.share } : {}),
      secondsLeft: message.secondsLeft,
      note: noteOf(state),
    })
  }

  if (message.type === 'text' && status.kind === 'shaders' && status.done !== null && status.total !== null) {
    return unlessSame(state, {
      kind: 'preparing',
      step: 'shaders',
      done: status.done,
      total: status.total,
      secondsLeft: null,
      note: noteOf(state),
    })
  }

  if (state.kind === 'ready') return STARTING // a run the launcher did not request (missed its start)

  if (message.type === 'note') {
    if (state.kind === 'preparing') {
      if (state.note?.note === message.note && state.note.text === message.text) return state
      return { ...state, note: { note: message.note, text: message.text } }
    }
    // PLAY's game starts once the list is found made before; a Compile only that finds it so just ends (no game).
    if (state.kind === 'starting' && message.note === 'made_before' && status.kind === 'play') return PLAYING
    return state
  }

  if (message.type === 'ended') {
    // The precompile of a PLAY run is over: the game goes on. A shader preparation's own end is its active:false.
    const preparingOrStarting = state.kind === 'starting' || state.kind === 'preparing'
    return status.kind === 'play' && preparingOrStarting ? PLAYING : state
  }

  return state
}

function reduceLog(state: RunState, lines: LogLine[]): RunState {
  // A game's telemetry line: the title is running. `RunStore` feeds log events only while a PLAY run is active (a
  // shader preparation's output is not the game's, whatever its lines say). While the run prepares, its end is the
  // backend's "" (`reduceStatus`); only the game's own frame line ("<fps> fps, <ms> ms/frame", leonida-gpu host.rs)
  // says the title runs then (a first start whose process ended without a note): a preparation line that merely holds
  // "N fps" does not.
  if (state.kind !== 'starting' && state.kind !== 'preparing') return state
  const plays =
    state.kind === 'preparing'
      ? (text: string) => (parseTelemetry(text)?.frameMs ?? null) !== null
      : (text: string) => parseTelemetry(text) !== null
  return lines.some((line) => plays(line.text)) ? PLAYING : state
}

export function reduceRun(state: RunState, event: RunEvent): RunState {
  switch (event.type) {
    case 'status':
      return reduceStatus(state, event.status)
    case 'log':
      return reduceLog(state, event.lines)
    case 'start-requested':
      return state.kind === 'ready' || state.kind === 'failed' ? STARTING : state
    case 'stop-requested':
      return state.kind === 'starting' || state.kind === 'preparing' || state.kind === 'playing'
        ? { kind: 'stopping' }
        : state
    case 'stop-refused':
      // Only while still stopping: a status that moved the run during the request wins.
      return state.kind === 'stopping' ? event.restore : state
    case 'start-failed':
      if (state.kind === 'stopping') return { kind: 'ready' } // stopped while the start was refused: nothing runs
      return state.kind === 'starting'
        ? {
            kind: 'failed',
            processKind: event.kind,
            reason: 'other',
            message: event.message,
            playedSecs: null,
            refused: true,
          }
        : state
    case 'start-cancelled':
      return state.kind === 'stopping' ? { kind: 'ready' } : state
    case 'start-held':
      return state.kind === 'starting' ? { kind: 'ready' } : state
    case 'dismiss':
      return state.kind === 'failed' ? { kind: 'ready' } : state
  }
}
