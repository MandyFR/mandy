import { describe, expect, test } from 'vitest'
import type { PrepareState } from '../backend/types'
import { playScreen, type UpdateState } from './playScreen'
import type { RunState } from './run'

const READY: RunState = { kind: 'ready' }
const FAILED: RunState = { kind: 'failed', processKind: 'play', reason: 'other', message: 'x', playedSecs: null }
const preparing = (step: 'shaders' | 'pipelines'): RunState => ({
  kind: 'preparing',
  step,
  done: 1,
  total: 2,
  secondsLeft: null,
  note: null,
})

function screen(
  over: Partial<{
    setupDone: boolean
    run: RunState
    prepare: PrepareState
    update: UpdateState['kind']
    saving: boolean
  }>,
) {
  return playScreen({ setupDone: true, run: READY, prepare: 'prepared', update: 'idle', saving: false, ...over })
}

describe('playScreen', () => {
  test('preparing by step', () => {
    expect(screen({ run: preparing('shaders') })).toBe('compiling-shaders')
    expect(screen({ run: preparing('pipelines') })).toBe('compiling-pipelines')
  })

  test('starting, playing and stopping', () => {
    expect(screen({ run: { kind: 'starting' } })).toBe('starting')
    expect(screen({ run: { kind: 'playing' } })).toBe('playing')
    expect(screen({ run: { kind: 'stopping' } })).toBe('stopping')
  })

  test('PLAY pressed when it will compile first: the compile screen from the click on, never Launching', () => {
    // The backend says "Starting Play" and its notes before the first "@shaders"/"@pipelines"; the player has already
    // been told PLAY compiles first, so the page stays "(Not) ready" on step 1 instead of flashing Ready / Launching.
    expect(screen({ run: { kind: 'starting' }, prepare: 'not_prepared' })).toBe('compiling-shaders')
    expect(screen({ run: { kind: 'starting' }, prepare: 'new_driver' })).toBe('compiling-pipelines')
    expect(screen({ run: { kind: 'starting' }, prepare: 'prepared' })).toBe('starting')
    expect(screen({ run: { kind: 'starting' }, prepare: 'unknown' })).toBe('starting')
  })

  test('while the settings are saved before a start nothing runs yet: Starting, whatever the pipelines’ state', () => {
    for (const prepare of ['not_prepared', 'new_driver', 'prepared', 'unknown'] as const) {
      expect(screen({ run: { kind: 'starting' }, prepare, saving: true }), prepare).toBe('starting')
    }
  })

  test('a run beats everything else, even a setup not done', () => {
    expect(screen({ setupDone: false, run: { kind: 'playing' }, update: 'available', prepare: 'not_prepared' })).toBe(
      'playing',
    )
  })

  test('preparing + update available is compiling-pipelines', () => {
    expect(screen({ run: preparing('pipelines'), update: 'available' })).toBe('compiling-pipelines')
  })

  test('setup not done is first-run', () => {
    expect(screen({ setupDone: false })).toBe('first-run')
  })

  test('failed + setup not done is first-run', () => {
    expect(screen({ setupDone: false, run: FAILED })).toBe('first-run')
  })

  test('failed', () => {
    expect(screen({ run: FAILED })).toBe('failed')
  })

  test('failed beats an update and the prepare state', () => {
    expect(screen({ run: FAILED, update: 'available', prepare: 'not_prepared' })).toBe('failed')
  })

  test('update available', () => {
    expect(screen({ update: 'available' })).toBe('update-ready')
  })

  test('update available beats the prepare state', () => {
    expect(screen({ update: 'available', prepare: 'not_prepared' })).toBe('update-ready')
    expect(screen({ update: 'available', prepare: 'new_driver' })).toBe('update-ready')
  })

  test('not_prepared is first-start, new_driver is new-driver', () => {
    expect(screen({ prepare: 'not_prepared' })).toBe('first-start')
    expect(screen({ prepare: 'new_driver' })).toBe('new-driver')
  })

  test('prepared is ready', () => {
    expect(screen({ prepare: 'prepared' })).toBe('ready')
  })

  // prepare_state answers unknown for a new leonida.exe alone, an older launcher's record, or an identity part it could
  // not read: the game may compile first, or not. Its own screen, neither Ready nor a first start.
  test('unknown is may-compile, neither ready nor a first start', () => {
    expect(screen({ prepare: 'unknown' })).toBe('may-compile')
  })

  test('update available beats unknown, and a failure too', () => {
    expect(screen({ update: 'available', prepare: 'unknown' })).toBe('update-ready')
    expect(screen({ run: FAILED, prepare: 'unknown' })).toBe('failed')
  })

  test.each(['idle', 'checking', 'up-to-date', 'installing', 'failed'] as const)(
    'update %s does not show update-ready',
    (update) => {
      expect(screen({ update })).toBe('ready')
    },
  )
})
