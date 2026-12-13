import { describe, expect, test } from 'vitest'
import type { ProcessStatus } from '../backend/types'
import recordedFirstStart from './fixtures/recorded-first-start.json'
import { compileFraction } from './playView'
import { replayStatuses } from './replay'
import { reduceRun, type RunEvent } from './run'

function status(patch: Partial<ProcessStatus>): ProcessStatus {
  return {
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
  }
}

describe('replayStatuses', () => {
  test('starting, playing, ready: the final state and the kinds it went through', () => {
    const result = replayStatuses([
      status({ message: 'Starting Play' }),
      status({ message: '@note pipelines: the list was made before (hand-made)' }),
      status({ message: 'Game running' }),
      status({ active: false, message: 'Play finished', playedSecs: 95 }),
    ])
    expect(result.kinds).toEqual(['ready', 'starting', 'playing', 'ready'])
    expect(result.state).toEqual({ kind: 'ready' })
  })

  test('feeds the same reducer as the app: the result equals a reduceRun fold', () => {
    const statuses = [
      status({ message: 'Starting Play' }),
      status({ message: '@pipelines 40', done: 2, total: 10 }),
      status({ active: false, failed: true, reason: 'device_lost', message: 'lost', playedSecs: 3 }),
    ]
    let expected = { kind: 'ready' } as ReturnType<typeof replayStatuses>['state']
    for (const s of statuses) expected = reduceRun(expected, { type: 'status', status: s })
    const result = replayStatuses(statuses)
    expect(result.state).toEqual(expected)
    expect(result.kinds).toEqual(['ready', 'starting', 'preparing', 'failed'])
  })

  test('an empty recording stays ready', () => {
    expect(replayStatuses([])).toEqual({ state: { kind: 'ready' }, kinds: ['ready'] })
  })

  test('starts from the given state', () => {
    const result = replayStatuses([status({ active: false, message: 'Play finished' })], { kind: 'playing' })
    expect(result.kinds).toEqual(['playing', 'ready'])
  })
})

// A recorded first start (beta 01d606c54), in its shape, as process.rs now words it:
// the shaders' full line came three times, then the pipeline list; the summary keeps the bar full through the
// pipeline-blob step (whose lines send no status), and "" comes only with "The pipeline list is made".
describe('a recorded first start (beta 01d606c54)', () => {
  const launched = [
    status({ message: 'Starting Play' }),
    status({ message: 'Game running' }),
    status({ message: '@note First start with this pipeline list: every pipeline is made now, before the game.' }),
  ]
  const shaders = [
    status({ message: '@shaders 5832', done: 15, total: 54321 }),
    status({ message: '@shaders 52', done: 27000, total: 54321 }),
    status({ message: '@shaders 2', done: 53000, total: 54321 }),
    status({ message: '@shaders 0', done: 54321, total: 54321 }),
    status({ message: '@shaders 0', done: 54321, total: 54321 }),
    status({ message: '@shaders 0', done: 54321, total: 54321 }),
  ]
  const pipelines = [
    status({ message: '@pipelines 0', done: 0, total: 12345 }),
    status({ message: '@pipelines 3938', done: 27, total: 12345 }),
    status({ message: '@pipelines 0', done: 12345, total: 12345 }),
    status({ message: '@pipelines 0', done: 12345, total: 12345 }), // the summary, before the pipeline-blob step
  ]
  const listMade = status({ message: '' })

  test('starting, preparing, then playing only when the pipeline list is made', () => {
    expect(replayStatuses([...launched, ...shaders, ...pipelines]).kinds).toEqual(['ready', 'starting', 'preparing'])
    expect(replayStatuses([...launched, ...shaders, ...pipelines, listMade]).kinds).toEqual([
      'ready',
      'starting',
      'preparing',
      'playing',
    ])
  })

  test('the shaders at their end show their step at 100 %, then the pipelines go from 0 to 100 % and stay there', () => {
    const shadersDone = replayStatuses([...launched, ...shaders]).state
    expect(shadersDone).toMatchObject({ kind: 'preparing', step: 'shaders', secondsLeft: 0 })
    expect(compileFraction(shadersDone)).toBe(1)
    const pipelinesStart = replayStatuses([...launched, ...shaders, ...pipelines.slice(0, 1)]).state
    expect(pipelinesStart).toMatchObject({ kind: 'preparing', step: 'pipelines', secondsLeft: 0 })
    expect(compileFraction(pipelinesStart)).toBe(0)
    const pipelinesDone = replayStatuses([...launched, ...shaders, ...pipelines]).state
    expect(pipelinesDone).toMatchObject({ kind: 'preparing', step: 'pipelines', secondsLeft: 0 })
    expect(compileFraction(pipelinesDone)).toBe(1)
  })
})

// A recorded first start (beta 01d606c54), as fixtures/recorded-first-start.json holds it (recorded with `?record=1`,
// the messages that are not the launcher's own replaced, the progress runs thinned): the cached shaders read, then
// the pipeline list made, then the game. The precompile's end is its last active "" ("The pipeline list is made").
describe('a recorded first start (beta 01d606c54), replayed', () => {
  const statuses = (recordedFirstStart.events as unknown as RunEvent[]).flatMap((event) =>
    event.type === 'status' ? [event.status] : [],
  )
  const firstShaders = statuses.findIndex((s) => s.message.startsWith('@shaders '))
  const firstPipelines = statuses.findIndex((s) => s.message.startsWith('@pipelines '))
  const end = statuses.map((s) => s.active && s.message === '').lastIndexOf(true)

  test('holds its shaders, then its pipelines, then the precompile end', () => {
    expect(firstShaders).toBeGreaterThan(0)
    expect(firstPipelines).toBeGreaterThan(firstShaders)
    expect(end).toBeGreaterThan(firstPipelines)
  })

  test('never shows playing between its first @shaders and the precompile end, then plays', () => {
    const before = replayStatuses(statuses.slice(0, firstShaders)).state
    expect(before).toEqual({ kind: 'starting' })
    expect(replayStatuses(statuses.slice(firstShaders, end), before).kinds).toEqual(['starting', 'preparing'])
    expect(replayStatuses(statuses.slice(firstShaders, end + 1), before).kinds).toEqual([
      'starting',
      'preparing',
      'playing',
    ])
  })
})

// A first start with nothing to make (its list made here for another driver, every pipeline found made before by what
// is in it), as process.rs words it: its list line gives 0 of 0, kept by its summary through the pipeline-blob step.
describe('a first start with nothing to make', () => {
  const statuses = [
    status({ message: 'Starting Play' }),
    status({ message: 'Game running' }),
    status({ message: "@note The pipeline list's precompile runs again (made here for another driver)." }),
    status({ message: '@shaders 0', done: 54321, total: 54321 }),
    status({ message: '@pipelines 0', done: 0, total: 0 }),
    status({ message: '@pipelines 0', done: 0, total: 0 }), // the summary, before the pipeline-blob step
  ]

  test('shows its pipelines step complete until the list is made', () => {
    const state = replayStatuses(statuses).state
    expect(state).toMatchObject({ kind: 'preparing', step: 'pipelines', done: 0, total: 0 })
    expect(compileFraction(state)).toBe(1)
  })
})
