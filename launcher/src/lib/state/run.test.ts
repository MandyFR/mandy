import { describe, expect, test } from 'vitest'
import type { LogLine, ProcessStatus } from '../backend/types'
import { crashMessageId, reduceRun, toCrashReason, type RunEvent, type RunState } from './run'
import crashDeviceLost from './fixtures/crash-device-lost.json'
import firstStart from './fixtures/first-start.json'
import launchPrepared from './fixtures/launch-prepared.json'
import prepareKindShaders from './fixtures/prepare-kind-shaders.json'
import recordedFirstStart from './fixtures/recorded-first-start.json'
import recordedPlay from './fixtures/recorded-play.json'
import startRejected from './fixtures/start-rejected.json'
import stopDuringCompile from './fixtures/stop-during-compile.json'

const READY: RunState = { kind: 'ready' }
const STARTING: RunState = { kind: 'starting' }
const PLAYING: RunState = { kind: 'playing' }
const STOPPING: RunState = { kind: 'stopping' }
const FAILED: RunState = { kind: 'failed', processKind: 'play', reason: 'other', message: 'old', playedSecs: null }
const PIPELINES: RunState = {
  kind: 'preparing',
  step: 'pipelines',
  done: 10,
  total: 100,
  secondsLeft: 40,
  note: null,
}
const SHADERS: RunState = { kind: 'preparing', step: 'shaders', done: 5, total: 50, secondsLeft: null, note: null }

function status(patch: Partial<ProcessStatus>): RunEvent {
  return {
    type: 'status',
    status: {
      kind: 'play',
      active: true,
      message: '',
      done: null,
      total: null,
      failed: false,
      diagnostic: false,
      reason: null,
      playedSecs: null,
      ...patch,
    },
  }
}

function log(...texts: string[]): RunEvent {
  const lines: LogLine[] = texts.map((text) => ({ source: 'stdout', text }))
  return { type: 'log', lines }
}

describe('reduceRun: starting a run', () => {
  test.each([READY, FAILED])('start-requested from %o gives starting', (from) => {
    expect(reduceRun(from, { type: 'start-requested' })).toEqual(STARTING)
  })

  test.each([STARTING, PIPELINES, PLAYING, STOPPING])('start-requested from %o changes nothing', (from) => {
    expect(reduceRun(from, { type: 'start-requested' })).toBe(from)
  })

  test('start-failed from starting gives failed{play, other, message, null}, marked refused (the game never opened)', () => {
    expect(
      reduceRun(STARTING, { type: 'start-failed', message: 'An operation is already running', kind: 'play' }),
    ).toEqual({
      kind: 'failed',
      processKind: 'play',
      reason: 'other',
      message: 'An operation is already running',
      playedSecs: null,
      refused: true,
    })
  })

  test('a refused Compile only keeps its kind (its notice is not about the game)', () => {
    expect(reduceRun(STARTING, { type: 'start-failed', message: 'x', kind: 'shaders' })).toMatchObject({
      kind: 'failed',
      processKind: 'shaders',
      refused: true,
    })
  })

  test('a failure keeps what the game itself gave up with', () => {
    const failed = { active: false, failed: true, reason: 'other', message: 'x' } as const
    expect(reduceRun(STARTING, status({ ...failed, said: 'the disk is full' }))).toMatchObject({
      kind: 'failed',
      said: 'the disk is full',
    })
    expect(reduceRun(STARTING, status({ ...failed, said: null }))).not.toHaveProperty('said')
    const removed = 'DXGI_ERROR_DEVICE_HUNG (0x887A0006)'
    expect(reduceRun(STARTING, status({ ...failed, removed }))).toMatchObject({ removed })
    const raisedClocks = '+250 / +1000 MHz'
    expect(reduceRun(STARTING, status({ ...failed, raisedClocks }))).toMatchObject({ raisedClocks })
    expect(reduceRun(STARTING, status({ ...failed, raisedClocks: null }))).not.toHaveProperty('raisedClocks')
    expect(reduceRun(STARTING, status({ ...failed, removed: null, nvidiaCompiler: false }))).not.toHaveProperty(
      'removed',
    )
    expect(reduceRun(STARTING, status({ ...failed, nvidiaCompiler: true }))).toMatchObject({ nvidiaCompiler: true })
    const driver = 'nvgpucomp64.dll'
    expect(reduceRun(STARTING, status({ ...failed, driver }))).toMatchObject({ driver })
    expect(reduceRun(STARTING, status({ ...failed, driver: null }))).not.toHaveProperty('driver')
  })

  test('a failure the backend reports at the end of a run is not a refused start', () => {
    const next = reduceRun(STARTING, status({ active: false, failed: true, reason: 'other', message: 'x' }))
    expect(next.kind).toBe('failed')
    expect(next).not.toHaveProperty('refused')
  })

  test('start-failed from stopping gives ready (the user asked to stop; nothing runs)', () => {
    expect(
      reduceRun(STOPPING, { type: 'start-failed', message: 'An operation is already running', kind: 'play' }),
    ).toEqual(READY)
  })

  test.each([READY, PLAYING, PIPELINES])('start-failed from %o changes nothing', (from) => {
    expect(reduceRun(from, { type: 'start-failed', message: 'x', kind: 'play' })).toBe(from)
  })

  test('start-cancelled from stopping gives ready (stopped while the settings were saved: nothing was started)', () => {
    expect(reduceRun(STOPPING, { type: 'start-cancelled' })).toEqual(READY)
  })

  test.each([READY, STARTING, PIPELINES, PLAYING, FAILED])('start-cancelled from %o changes nothing', (from) => {
    expect(reduceRun(from, { type: 'start-cancelled' })).toBe(from)
  })

  test('a status of kind profile changes nothing', () => {
    for (const from of [READY, STARTING, PIPELINES, PLAYING, STOPPING, FAILED]) {
      expect(reduceRun(from, status({ kind: 'profile', message: 'Applying NVIDIA shader profile' }))).toBe(from)
      expect(reduceRun(from, status({ kind: 'profile', active: false, failed: true, reason: 'other' }))).toBe(from)
    }
  })
})

describe('reduceRun: phases', () => {
  test.each([READY, STARTING, PLAYING, PIPELINES, SHADERS])('a phase message from %o gives preparing', (from) => {
    expect(reduceRun(from, status({ message: '@shaders 120', done: 3, total: 40 }))).toEqual({
      kind: 'preparing',
      step: 'shaders',
      done: 3,
      total: 40,
      secondsLeft: 120,
      note: null,
    })
  })

  test('the precompile start (done 0, total N, @pipelines 0) gives preparing{pipelines, 0, N, 0}', () => {
    expect(reduceRun(STARTING, status({ message: '@pipelines 0', done: 0, total: 900 }))).toEqual({
      kind: 'preparing',
      step: 'pipelines',
      done: 0,
      total: 900,
      secondsLeft: 0,
      note: null,
    })
  })

  test('a phase keeps the note already shown', () => {
    const noted: RunState = { ...PIPELINES, note: { note: 'made_again', text: 'The pipeline list' } }
    const next = reduceRun(noted, status({ message: '@pipelines 30', done: 20, total: 100 }))
    expect(next).toMatchObject({ kind: 'preparing', done: 20, secondsLeft: 30 })
    expect(next).toHaveProperty('note', noted.note)
  })

  test('a phase while stopping or failed changes nothing', () => {
    expect(reduceRun(STOPPING, status({ message: '@pipelines 3', done: 1, total: 9 }))).toBe(STOPPING)
    expect(reduceRun(FAILED, status({ message: '@pipelines 3', done: 1, total: 9 }))).toBe(FAILED)
  })
})

describe('reduceRun: an unchanged progress status', () => {
  test('the same phase, done and total return the same preparing object', () => {
    expect(reduceRun(PIPELINES, status({ message: '@pipelines 40', done: 10, total: 100 }))).toBe(PIPELINES)
  })

  test('the same shader progress returns the same preparing object', () => {
    expect(reduceRun(SHADERS, status({ kind: 'shaders', message: 'Translating', done: 5, total: 50 }))).toBe(SHADERS)
  })

  test('the note already shown returns the same preparing object', () => {
    const text = "The pipeline list's precompile is running"
    const noted: RunState = { ...PIPELINES, note: { note: 'made_again', text } }
    expect(reduceRun(noted, status({ message: `@note ${text}` }))).toBe(noted)
  })

  test('a progress that moves still gives a new state', () => {
    expect(reduceRun(PIPELINES, status({ message: '@pipelines 30', done: 20, total: 100 }))).toEqual({
      ...PIPELINES,
      done: 20,
      secondsLeft: 30,
    })
  })

  // One part changed, the others as shown: the status is still taken in.
  test('only the step changes: the other phase is shown', () => {
    expect(reduceRun(PIPELINES, status({ message: '@shaders 40', done: 10, total: 100 }))).toEqual({
      ...PIPELINES,
      step: 'shaders',
    })
  })

  test('only the seconds left change: the time left moves on (it does not freeze)', () => {
    expect(reduceRun(PIPELINES, status({ message: '@pipelines 39', done: 10, total: 100 }))).toEqual({
      ...PIPELINES,
      secondsLeft: 39,
    })
  })

  test('only the total changes: the new total is shown', () => {
    expect(reduceRun(PIPELINES, status({ message: '@pipelines 40', done: 10, total: 120 }))).toEqual({
      ...PIPELINES,
      total: 120,
    })
  })
})

describe('reduceRun: shaders kind with done/total', () => {
  const line = status({ kind: 'shaders', message: 'PROGRESS 120/500 translated', done: 120, total: 500 })
  test.each([READY, STARTING, PLAYING, PIPELINES, SHADERS])(
    'a progress text from %o gives preparing{shaders}',
    (from) => {
      expect(reduceRun(from, line)).toEqual({
        kind: 'preparing',
        step: 'shaders',
        done: 120,
        total: 500,
        secondsLeft: null,
        note: null,
      })
    },
  )

  test('a text with no done/total does not move starting', () => {
    expect(reduceRun(STARTING, status({ kind: 'shaders', message: 'Preparing shaders' }))).toBe(STARTING)
  })

  test('a play text with done/total is not shader progress', () => {
    expect(reduceRun(STARTING, status({ message: 'Game running', done: 4, total: 9 }))).toBe(STARTING)
  })

  test('stopping ignores it', () => {
    expect(reduceRun(STOPPING, line)).toBe(STOPPING)
  })

  test('the note already shown stays', () => {
    const noted: RunState = { ...SHADERS, note: { note: 'first_start', text: 'First start with this pipeline list' } }
    const next = reduceRun(noted, line)
    expect(next).toMatchObject({ kind: 'preparing', step: 'shaders', done: 120, total: 500 })
    expect(next).toHaveProperty('note', noted.note)
  })
})

describe('reduceRun: notes', () => {
  const first = status({ message: '@note First start with this pipeline list is needed' })

  test('in preparing the step stays and the note is kept', () => {
    const next = reduceRun(PIPELINES, first)
    expect(next).toEqual({
      ...PIPELINES,
      note: { note: 'first_start', text: 'First start with this pipeline list is needed' },
    })
  })

  test('a note with the same id but a new text shows the new text', () => {
    const noted: RunState = {
      ...PIPELINES,
      note: { note: 'made_again', text: "The pipeline list's precompile runs again" },
    }
    const text = "The pipeline list's precompile failed (3 pipelines not made); the next start tries again."
    expect(reduceRun(noted, status({ message: `@note ${text}` }))).toEqual({
      ...PIPELINES,
      note: { note: 'made_again', text },
    })
  })

  test('a note outside the list is kept with a null id', () => {
    const next = reduceRun(SHADERS, status({ message: '@note something else' }))
    expect(next).toMatchObject({ kind: 'preparing', step: 'shaders', note: { note: null, text: 'something else' } })
  })

  test('made_before in starting gives playing', () => {
    expect(reduceRun(STARTING, status({ message: '@note pipelines: the list was made before (invented)' }))).toEqual(
      PLAYING,
    )
  })

  // A Compile only that finds the list made before says the same note as PLAY, then exits: no game starts after it.
  test('made_before in a Compile only never gives playing', () => {
    const note = '@note pipelines: the list was made before, nothing to make (12 ms)'
    expect(reduceRun(STARTING, status({ kind: 'shaders', message: note }))).toBe(STARTING)
    const run = [
      status({ kind: 'shaders', message: 'Starting Prepare Shaders' }),
      status({ kind: 'shaders', message: note }),
      status({ kind: 'shaders', message: '' }),
      status({ kind: 'shaders', active: false, message: 'Prepare Shaders finished' }),
    ]
    const kinds = run.reduce<RunState[]>((seen, event) => [...seen, reduceRun(seen.at(-1) ?? STARTING, event)], [])
    expect(kinds.map((state) => state.kind)).toEqual(['starting', 'starting', 'starting', 'ready'])
  })

  test('another note in starting changes nothing', () => {
    expect(reduceRun(STARTING, first)).toBe(STARTING)
  })

  test('a note in playing changes nothing', () => {
    expect(reduceRun(PLAYING, first)).toBe(PLAYING)
  })
})

describe('reduceRun: the preparation ended', () => {
  test.each([STARTING, PIPELINES, SHADERS])('an empty message of kind play from %o gives playing', (from) => {
    expect(reduceRun(from, status({ message: '' }))).toEqual(PLAYING)
  })

  test('an empty message of kind shaders changes nothing', () => {
    expect(reduceRun(PIPELINES, status({ kind: 'shaders', message: '' }))).toBe(PIPELINES)
    expect(reduceRun(STARTING, status({ kind: 'shaders', message: '' }))).toBe(STARTING)
  })

  test('in playing it changes nothing', () => {
    expect(reduceRun(PLAYING, status({ message: '' }))).toBe(PLAYING)
  })
})

describe('reduceRun: telemetry in the log', () => {
  test('starting gives playing', () => {
    expect(reduceRun(STARTING, log('frame 57.3 fps, 17.4 ms/frame'))).toEqual(PLAYING)
  })

  // While a PLAY run prepares, its end is the backend's "" (the precompile's end). The game's own frame line
  // (leonida-gpu host.rs: "<fps> fps, <ms> ms/frame (...)") still says the title runs when that end was never said (a
  // first start whose process ended without a note); a preparation line that merely holds "N fps" does not.
  test("during the preparation the game's frame line gives playing (the store decides which runs feed logs)", () => {
    expect(reduceRun(PIPELINES, log('noise', 'frame 57.3 fps, 17.4 ms/frame'))).toEqual(PLAYING)
    expect(reduceRun(SHADERS, log('57.3 fps, 17.4 ms/frame (sample)'))).toEqual(PLAYING)
  })

  test('during the preparation a line that only holds "N fps" changes nothing', () => {
    expect(reduceRun(PIPELINES, log('noise', '60 fps'))).toBe(PIPELINES)
    expect(reduceRun(SHADERS, log('pipeline 12 (sample): the sample tool asked for 60 fps'))).toBe(SHADERS)
  })

  test('a line without telemetry changes nothing', () => {
    expect(reduceRun(STARTING, log('loading the title'))).toBe(STARTING)
    expect(reduceRun(PIPELINES, log('loading the title'))).toBe(PIPELINES)
  })

  test.each([READY, PLAYING, STOPPING, FAILED])('in %o it changes nothing', (from) => {
    expect(reduceRun(from, log('60 fps'))).toBe(from)
  })
})

describe('reduceRun: a status the launcher missed the request for', () => {
  test('ready + active status gives starting', () => {
    expect(reduceRun(READY, status({ message: 'Game running' }))).toEqual(STARTING)
    expect(reduceRun(READY, status({ kind: 'shaders', message: 'Preparing shaders' }))).toEqual(STARTING)
  })

  test('failed + active status changes nothing', () => {
    expect(reduceRun(FAILED, status({ message: 'Game running' }))).toBe(FAILED)
  })
})

describe('reduceRun: stopping', () => {
  test.each([STARTING, PIPELINES, SHADERS, PLAYING])('stop-requested from %o gives stopping', (from) => {
    expect(reduceRun(from, { type: 'stop-requested' })).toEqual(STOPPING)
  })

  test.each([READY, STOPPING, FAILED])('stop-requested from %o changes nothing', (from) => {
    expect(reduceRun(from, { type: 'stop-requested' })).toBe(from)
  })

  test('active:false (not failed) ends stopping in ready', () => {
    expect(reduceRun(STOPPING, status({ active: false, message: 'Game stopped', playedSecs: 12 }))).toEqual(READY)
  })

  test('active:false (failed) also ends stopping in ready', () => {
    expect(
      reduceRun(STOPPING, status({ active: false, failed: true, reason: 'other', message: 'killed', playedSecs: 3 })),
    ).toEqual(READY)
  })
})

describe('reduceRun: a refused stop', () => {
  test.each([STARTING, PIPELINES, PLAYING])('stop-refused from stopping restores %o', (back) => {
    expect(reduceRun(STOPPING, { type: 'stop-refused', restore: back })).toBe(back)
  })

  test.each([READY, STARTING, PLAYING, FAILED])(
    'stop-refused from %o changes nothing (a status moved the run)',
    (from) => {
      expect(reduceRun(from, { type: 'stop-refused', restore: SHADERS })).toBe(from)
    },
  )
})

describe('reduceRun: the run ended', () => {
  test.each([STARTING, PIPELINES, SHADERS, PLAYING, READY])(
    'active:false, failed:false from %o gives ready',
    (from) => {
      expect(reduceRun(from, status({ active: false, message: 'Play finished', playedSecs: 60 }))).toEqual(READY)
    },
  )

  test.each([STARTING, PIPELINES, SHADERS, PLAYING])('active:false, failed:true from %o gives failed', (from) => {
    expect(
      reduceRun(
        from,
        status({
          active: false,
          failed: true,
          reason: 'device_lost',
          message: 'The graphics device was lost (invented)',
          playedSecs: 754,
        }),
      ),
    ).toEqual({
      kind: 'failed',
      processKind: 'play',
      reason: 'device_lost',
      message: 'The graphics device was lost (invented)',
      playedSecs: 754,
    })
  })

  test('a failed run keeps the mods the game had loaded, and has none when there were none', () => {
    const lost = { active: false, failed: true, reason: 'device_lost', message: 'lost' } as const
    expect(reduceRun(STARTING, status({ ...lost, mods: ['one'] }))).toMatchObject({ kind: 'failed', mods: ['one'] })
    expect(reduceRun(STARTING, status({ ...lost, mods: [] }))).not.toHaveProperty('mods')
    expect(reduceRun(STARTING, status({ ...lost, modAtFault: 'one' }))).toMatchObject({ modAtFault: 'one' })
    expect(reduceRun(STARTING, status({ ...lost, modAtFault: null }))).not.toHaveProperty('modAtFault')
    expect(reduceRun(STARTING, status({ ...lost, shortFile: 'a.rpf (1.0 / 2.0 GB)' }))).toMatchObject({ shortFile: 'a.rpf (1.0 / 2.0 GB)' })
    expect(reduceRun(STARTING, status({ ...lost, shortFile: null }))).not.toHaveProperty('shortFile')
    expect(reduceRun(STARTING, status({ ...lost, damagedFile: 'a.rpf' }))).toMatchObject({ damagedFile: 'a.rpf' })
    expect(reduceRun(STARTING, status({ ...lost, damagedFile: null }))).not.toHaveProperty('damagedFile')
  })

  test('an end event in ready returns the same state object', () => {
    expect(reduceRun(READY, status({ active: false, message: 'Play finished' }))).toBe(READY)
  })

  test('a failed shader preparation keeps its kind; an unknown reason becomes other', () => {
    const next = reduceRun(
      SHADERS,
      status({ kind: 'shaders', active: false, failed: true, reason: null, message: 'Translation failed' }),
    )
    expect(next).toEqual({
      kind: 'failed',
      processKind: 'shaders',
      reason: 'other',
      message: 'Translation failed',
      playedSecs: null,
    })
  })

  test('a late end event does not wipe a failure that is still shown', () => {
    expect(reduceRun(FAILED, status({ active: false, message: 'Play finished' }))).toBe(FAILED)
  })
})

describe('reduceRun: dismiss', () => {
  test('failed gives ready', () => {
    expect(reduceRun(FAILED, { type: 'dismiss' })).toEqual(READY)
  })

  test.each([READY, STARTING, PIPELINES, PLAYING, STOPPING])('%o is unchanged', (from) => {
    expect(reduceRun(from, { type: 'dismiss' })).toBe(from)
  })
})

describe('toCrashReason', () => {
  test.each([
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
  ])('keeps %s', (reason) => {
    expect(toCrashReason(reason)).toBe(reason)
  })

  test('unknown, null and undefined give other', () => {
    expect(toCrashReason('banana')).toBe('other')
    // 0xC0000409 is a fail-fast now, not a certain out of memory: the old reason is no reason any more.
    expect(toCrashReason('out_of_memory')).toBe('other')
    expect(toCrashReason(null)).toBe('other')
    expect(toCrashReason(undefined)).toBe('other')
    expect(toCrashReason('')).toBe('other')
    expect(toCrashReason('toString')).toBe('other')
  })
})

describe('crashMessageId', () => {
  test('access violation while preparing shaders has its own id', () => {
    expect(crashMessageId('shaders', 'access_violation')).toBe('crash.prepare.access_violation')
  })

  test('every other pair is crash.<reason>', () => {
    expect(crashMessageId('play', 'device_lost')).toBe('crash.device_lost')
    expect(crashMessageId('play', 'access_violation')).toBe('crash.access_violation')
    expect(crashMessageId('shaders', 'device_lost')).toBe('crash.device_lost')
    expect(crashMessageId('profile', 'other')).toBe('crash.other')
  })
})

interface Fixture {
  events: RunEvent[]
  kinds: string[]
  final: RunState
}

const FIXTURES: [string, Fixture][] = [
  ['first-start', firstStart as unknown as Fixture],
  ['crash-device-lost', crashDeviceLost as unknown as Fixture],
  ['start-rejected', startRejected as unknown as Fixture],
  ['stop-during-compile', stopDuringCompile as unknown as Fixture],
  ['prepare-kind-shaders', prepareKindShaders as unknown as Fixture],
  ['launch-prepared', launchPrepared as unknown as Fixture],
  // Recorded with `?record=1` (backend/record.ts): a recorded first start (beta 01d606c54), then the start after it. The
  // messages that are not the launcher's own are replaced by neutral ones of the same kind; the progress runs thinned.
  // The recorder logs statuses only: the PLAY click's start-requested and the Stop click's stop-requested (each run
  // was ended by Stop, hence its last status `Game stopped`) are put back where the app dispatches them.
  [
    'recorded-first-start: compiling until its pipeline list is made, then playing until stopped',
    recordedFirstStart as unknown as Fixture,
  ],
  // Kept as recorded, not edited to the plan's starting → playing → ready: that PLAY first made the pipelines the first
  // start's session met while playing (its note, the cached shaders read, then the pipelines), then played.
  [
    'recorded-play, kept as recorded: after a first start, PLAY prepares the pipelines that session met, then plays',
    recordedPlay as unknown as Fixture,
  ],
]

describe('process-status sequences (fixtures follow process.rs emission order)', () => {
  test.each(FIXTURES)('%s', (_name, fixture) => {
    let state: RunState = { kind: 'ready' }
    const kinds: string[] = [state.kind]
    for (const event of fixture.events) {
      state = reduceRun(state, event)
      if (kinds[kinds.length - 1] !== state.kind) kinds.push(state.kind)
    }
    expect(kinds).toEqual(fixture.kinds)
    expect(state).toEqual(fixture.final)
  })

  test('crash-device-lost ends with the device_lost reason and 754 s played', () => {
    expect(crashDeviceLost.final).toMatchObject({ reason: 'device_lost', playedSecs: 754 })
  })

  test('start-rejected carries the backend message', () => {
    expect(startRejected.events).toContainEqual({
      type: 'start-failed',
      message: 'An operation is already running',
      kind: 'play',
    })
  })
})
