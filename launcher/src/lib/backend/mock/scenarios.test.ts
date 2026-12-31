import { describe, expect, test } from 'vitest'
import { SETTINGS_LAYOUT } from '../../settings/layout'
import { replayStatuses } from '../../state/replay'
import { reduceRun, type RunState } from '../../state/run'
import type { ProcessStatus } from '../types'
import { SCENARIO_NAMES, scenarios, type ScenarioName, type StatusStep } from './scenarios'

// Each preview scenario must reach the screen it is named after through the app's own reducer: the mock speaks the
// backend's status protocol (progress.ts), not English text the reducer reads as a game line.

const statusesOf = (script: readonly StatusStep[]): ProcessStatus[] =>
  script.flatMap((step) => (step.status ? [step.status] : []))

const replay = (name: ScenarioName): RunState => replayStatuses(statusesOf(scenarios[name].statusScript)).state

/** What the PLAY page shows along a script: the run kind, with the compile step while preparing. */
function screens(script: readonly StatusStep[]): string[] {
  let state: RunState = reduceRun({ kind: 'ready' }, { type: 'start-requested' })
  const seen = [state.kind as string]
  for (const status of statusesOf(script)) {
    state = reduceRun(state, { type: 'status', status })
    const shown = state.kind === 'preparing' ? `preparing:${state.step}` : state.kind
    if (seen.at(-1) !== shown) seen.push(shown)
  }
  return seen
}

describe('preview scenarios reach the screen they are named after', () => {
  test('compiling-shaders: the shaders step, with its progress', () => {
    expect(replay('compiling-shaders')).toMatchObject({ kind: 'preparing', step: 'shaders', total: 300 })
  })

  test('compiling-pipelines: the pipelines step, with its progress', () => {
    expect(replay('compiling-pipelines')).toMatchObject({ kind: 'preparing', step: 'pipelines', total: 400 })
  })

  test('starting stays on Launching; playing, console-busy and stopping reach the game', () => {
    expect(replay('starting').kind).toBe('starting')
    expect(replay('playing').kind).toBe('playing')
    expect(replay('console-busy').kind).toBe('playing')
    expect(replay('stopping').kind).toBe('playing') // STOP shows Stopping: see the stop delay test
  })

  test('failed: the game ran, then the failure', () => {
    expect(replayStatuses(statusesOf(scenarios.failed.statusScript)).kinds).toEqual([
      'ready',
      'starting',
      'playing',
      'failed',
    ])
  })
})

describe('PLAY in the preview', () => {
  test('first start: both compile steps, then the game', () => {
    expect(screens(scenarios['first-start'].statusScript)).toEqual([
      'starting',
      'preparing:shaders',
      'preparing:pipelines',
      'playing',
    ])
  })

  test('prepared: Launching, then the game', () => {
    expect(screens(scenarios.ready.statusScript)).toEqual(['starting', 'playing'])
  })

  test('first start: each compile step stays on screen long enough to read (1 s or more)', () => {
    const script = scenarios['first-start'].statusScript
    const time = (step: 'shaders' | 'pipelines'): number => {
      let at = 0
      let from: number | null = null
      let to: number | null = null
      for (const s of script) {
        at += s.delayMs
        const phase = s.status?.message.match(/^@(shaders|pipelines) /)?.[1]
        if (phase === step && from === null) from = at
        if (from !== null && to === null && phase !== undefined && phase !== step) to = at
        if (from !== null && to === null && s.status?.message === '') to = at
      }
      return (to ?? at) - (from ?? at)
    }
    expect(time('shaders')).toBeGreaterThanOrEqual(1000)
    expect(time('pipelines')).toBeGreaterThanOrEqual(1000)
  })
})

describe('preview scenarios hold launch values the real configuration accepts', () => {
  test('every launch row with its own choices shows one of them (no empty select in the preview)', () => {
    const rows = Object.values(SETTINGS_LAYOUT)
      .flat()
      .flatMap((section) => section.rows)
      .filter((row) => row.source.kind === 'launch' && row.options !== undefined)
    const stray: string[] = []
    for (const name of SCENARIO_NAMES) {
      const launch = scenarios[name].bootstrap.config.launch
      for (const row of rows) {
        if (row.source.kind !== 'launch') continue
        const value = String(launch[row.source.key] ?? '')
        if (!row.options?.some((option) => option.value === value)) stray.push(`${name}: ${row.id} = ${value}`)
      }
    }
    expect(stray).toEqual([])
  })
})
