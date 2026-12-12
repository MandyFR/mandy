import { beforeEach, describe, expect, test } from 'vitest'
import { i18n } from '../i18n/index.svelte'
import { statusChip } from './chip'
import type { PlayScreen } from './playScreen'
import type { RunState } from './run'

const READY: RunState = { kind: 'ready' }
const preparing = (step: 'shaders' | 'pipelines', done: number | null, total: number | null): RunState => ({
  kind: 'preparing',
  step,
  done,
  total,
  secondsLeft: null,
  note: null,
})

beforeEach(() => i18n.setLang('en'))

describe('the chip column of the mockup, one case per screen', () => {
  test.each<[PlayScreen, RunState, string, string]>([
    ['ready', READY, 'Ready', 'ok'],
    ['update-ready', READY, 'Ready', 'ok'],
    ['first-start', READY, 'Not ready', 'idle'],
    ['new-driver', READY, 'Not ready', 'idle'],
    // Unknown: neutral (grey), neither Ready (green) nor a warning.
    ['may-compile', READY, 'May compile', 'idle'],
    ['starting', { kind: 'starting' }, 'Launching', 'busy'],
    ['stopping', { kind: 'stopping' }, 'Stopping', 'busy'],
    ['failed', READY, 'Last run failed', 'warn'],
    ['first-run', READY, 'Setup needed', 'idle'],
  ])('%s', (screen, run, text, tone) => {
    expect(statusChip(screen, run, null)).toEqual({ text, tone })
  })

  test('compiling shaders: the percentage of the step in progress', () => {
    expect(statusChip('compiling-shaders', preparing('shaders', 12191, 26503), null)).toEqual({
      text: 'Compiling shaders · 46%',
      tone: 'busy',
    })
  })

  test('compiling pipelines names its own step, with its own percentage (the PLAY steps: Shaders, Pipelines)', () => {
    expect(statusChip('compiling-pipelines', preparing('pipelines', 40468, 94112), null)).toEqual({
      text: 'Compiling pipelines · 43%',
      tone: 'busy',
    })
  })

  test('each step names itself, with or without its percentage', () => {
    expect(statusChip('compiling-shaders', preparing('shaders', 50, 100), null).text).toBe('Compiling shaders · 50%')
    expect(statusChip('compiling-pipelines', preparing('pipelines', 69, 100), null).text).toBe(
      'Compiling pipelines · 69%',
    )
    expect(statusChip('compiling-pipelines', preparing('pipelines', null, null), null).text).toBe('Compiling pipelines')
    // A new driver's PLAY, before its first progress line: the pipelines step it is about to run.
    expect(statusChip('compiling-pipelines', { kind: 'starting' }, null).text).toBe('Compiling pipelines')
  })

  test('each step in French', () => {
    i18n.setLang('fr')
    expect(statusChip('compiling-shaders', preparing('shaders', 50, 100), null).text).toBe(
      'Compilation des shaders · 50\u00a0%',
    )
    expect(statusChip('compiling-pipelines', preparing('pipelines', 69, 100), null).text).toBe(
      'Compilation des pipelines · 69\u00a0%',
    )
  })

  test('compiling without a known total has no percentage', () => {
    expect(statusChip('compiling-shaders', preparing('shaders', null, null), null)).toEqual({
      text: 'Compiling shaders',
      tone: 'busy',
    })
    expect(statusChip('compiling-shaders', preparing('shaders', 5, 0), null).text).toBe('Compiling shaders')
  })

  test('playing shows the session time as m:ss: 754 s is 12:34', () => {
    expect(statusChip('playing', { kind: 'playing' }, 754)).toEqual({ text: 'Playing · 12:34', tone: 'ok' })
  })

  test('playing at 0 s shows 0:00', () => {
    expect(statusChip('playing', { kind: 'playing' }, 0).text).toBe('Playing · 0:00')
  })

  test('playing with no time (the window is not seen, the clock stands still) says Playing with no stale time', () => {
    expect(statusChip('playing', { kind: 'playing' }, null)).toEqual({ text: 'Playing', tone: 'ok' })
    i18n.setLang('fr')
    expect(statusChip('playing', { kind: 'playing' }, null).text).toBe('En jeu')
  })

  test('the session time reads as on the PLAY line: no leading zero, an hour stays in minutes', () => {
    expect(statusChip('playing', { kind: 'playing' }, 183).text).toBe('Playing · 3:03')
    expect(statusChip('playing', { kind: 'playing' }, 3754).text).toBe('Playing · 62:34')
  })

  test('a crash says the last run failed; a refused start does not (no run took place): "Not started", grey', () => {
    const crash: Extract<RunState, { kind: 'failed' }> = {
      kind: 'failed',
      processKind: 'play',
      reason: 'other',
      message: 'x',
      playedSecs: 30,
    }
    expect(statusChip('failed', crash, null)).toEqual({ text: 'Last run failed', tone: 'warn' })
    expect(statusChip('failed', { ...crash, playedSecs: null, refused: true }, null)).toEqual({
      text: 'Not started',
      tone: 'idle',
    })
  })
})

test('the text follows the language', () => {
  i18n.setLang('fr')
  expect(statusChip('ready', READY, null).text).toBe('Prêt')
  expect(statusChip('first-start', READY, null).text).toBe('Pas prêt')
  i18n.setLang('en')
})
