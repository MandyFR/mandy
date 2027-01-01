import { render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import type { BenchmarkRequest, BenchmarkRun } from '../../lib/backend/types'
import { i18n } from '../../lib/i18n/index.svelte'
import { testBackend } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'

const env: MotionEnv = {
  now: () => Date.now(),
  setTimer: () => () => {},
  listen: () => () => {},
  visible: () => true,
  focused: () => Promise.resolve(true),
  onFocusChanged: () => Promise.resolve(() => {}),
  reducedMotion: () => ({ matches: true, onChange: () => () => {} }),
  minimized: () => Promise.resolve(false),
  onResized: () => Promise.resolve(() => {}),
}

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})

afterEach(() => {
  vi.restoreAllMocks()
})

function run(changes: Partial<BenchmarkRun>): BenchmarkRun {
  const figures = { fps_mean: 60, frametime_p95_ms: 20, frametime_p99_ms: 25, duration_s: 172 }
  return {
    id: 'run-1',
    batch: 'b',
    variant: 0,
    repeat: 1,
    warmup: false,
    warmed: false,
    started: 1798560000,
    duration: 90,
    track: 'jason-house',
    trackHash: 'a',
    note: '',
    status: 'complete',
    message: null,
    settings: { resolution: '3840x2160', upscaler: 'dlss', upscaler_mode: 'quality' },
    mandy: '2.2.5',
    virage: '1.0.0',
    adapter: 'A card',
    percentiles: [20, 25],
    summary: figures,
    passes: [{ name: 'one', summary: figures }],
    ...changes,
  }
}

async function details(of: BenchmarkRun, save = () => Promise.resolve(true)) {
  const backend = testBackend({
    commands: {
      benchmarkHistory: () => Promise.resolve({ active: false, runs: [of] }),
      saveBenchmarkFrames: save,
    },
  })
  render(App, { backend: backend.backend, motionEnv: env })
  await screen.findByRole('tablist')
  const user = userEvent.setup()
  await user.click(await screen.findByRole('tab', { name: 'Benchmark' }))
  await user.click(await screen.findByRole('button', { name: 'Details' }))
  return { user, calls: backend.calls }
}

const OTHER_SETTINGS = /PortWatch asks for a 4K output/

test('a finished run gives its frame times to a PortWatch report', async () => {
  const { user, calls } = await details(run({}))
  expect(screen.queryByText(OTHER_SETTINGS)).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Save for PortWatch' }))
  expect(calls['saveBenchmarkFrames']).toEqual([['run-1']])
  await waitFor(() => expect(screen.getByText('File saved.')).toBeTruthy())
})

test('a run with other settings than PortWatch wants says so', async () => {
  await details(run({ settings: { resolution: '2560x1440', upscaler: 'dlss', upscaler_mode: 'quality' } }))
  expect(screen.getByText(OTHER_SETTINGS)).toBeTruthy()
})

test('a run of less than a minute is too short for PortWatch', async () => {
  const summary = { fps_mean: 60, frametime_p95_ms: 20, frametime_p99_ms: 25, duration_s: 46 }
  await details(run({ summary }))
  expect(screen.getByText(/at least a minute/)).toBeTruthy()
  expect((screen.getByRole('button', { name: 'Save for PortWatch' }) as HTMLButtonElement).disabled).toBe(true)
})

test('a file that could not be written is told', async () => {
  const { user } = await details(run({}), () => Promise.reject(new Error('The disk is full')))
  await user.click(screen.getByRole('button', { name: 'Save for PortWatch' }))
  await waitFor(() => expect(screen.getByText('The disk is full')).toBeTruthy())
})

test('a run with other programs at work beside it can be saved too', async () => {
  await details(run({ status: 'contaminated' }))
  expect(screen.getByRole('button', { name: 'Save for PortWatch' })).toBeTruthy()
})

test('a run that failed has nothing to save', async () => {
  await details(run({ status: 'failed' }))
  expect(screen.queryByRole('button', { name: 'Save for PortWatch' })).toBeNull()
})

test('a run of an older VIrage has nothing to save', async () => {
  await details(run({ virage: '0.7.2', percentiles: null }))
  expect(screen.queryByRole('button', { name: 'Save for PortWatch' })).toBeNull()
})

test('the PortWatch track takes the place of every other option', async () => {
  const start = vi.fn((_config: unknown, _request: BenchmarkRequest) => Promise.resolve())
  const backend = testBackend({
    commands: {
      benchmarkHistory: () => Promise.resolve({ active: false, runs: [] }),
      startBenchmark: start,
    },
  })
  render(App, { backend: backend.backend, motionEnv: env })
  await screen.findByRole('tablist')
  const user = userEvent.setup()
  await user.click(await screen.findByRole('tab', { name: 'Benchmark' }))
  const button = await screen.findByRole('button', { name: 'Start benchmark' })
  await waitFor(() => expect(button).toBeEnabled())
  await user.click(button)
  expect(start.mock.lastCall?.[1].portwatch).toBeNull()
  await user.click(await screen.findByText('Series X', { selector: 'label *, button, button *, label' }))
  expect(screen.getByText(/Seven passes in one game/)).toBeInTheDocument()
  expect(screen.getByRole('switch', { name: 'Unlimited FPS' })).toBeDisabled()
  await user.click(await screen.findByRole('button', { name: 'Start benchmark' }))
  await waitFor(() => expect(start).toHaveBeenCalledTimes(2))
  expect(start.mock.lastCall?.[1]).toMatchObject({ portwatch: 'series-x', short: false, variants: [] })
  await user.click(await screen.findByText('Downtown, 4 min', { selector: 'label *, button, button *, label' }))
  expect(screen.getByText(/The downtown pass alone/)).toBeInTheDocument()
  await user.click(await screen.findByRole('button', { name: 'Start benchmark' }))
  await waitFor(() => expect(start).toHaveBeenCalledTimes(3))
  expect(start.mock.lastCall?.[1]).toMatchObject({ portwatch: 'series-x', short: true, variants: [] })
})

test('a Mac flies the PortWatch track alone, and begins with the one for Series S', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)',
  )
  const start = vi.fn((_config: unknown, _request: BenchmarkRequest) => Promise.resolve())
  const backend = testBackend({
    commands: {
      benchmarkHistory: () => Promise.resolve({ active: false, runs: [] }),
      startBenchmark: start,
    },
  })
  render(App, { backend: backend.backend, motionEnv: env })
  await screen.findByRole('tablist')
  const user = userEvent.setup()
  await user.click(await screen.findByRole('tab', { name: 'Benchmark' }))
  const button = await screen.findByRole('button', { name: 'Start benchmark' })
  await waitFor(() => expect(button).toBeEnabled())
  expect(screen.getByText(/Seven passes in one game/)).toBeInTheDocument()
  expect(screen.queryByRole('switch', { name: 'Unlimited FPS' })).toBeNull()
  expect(screen.queryByText('Comparison mode')).toBeNull()
  await user.click(button)
  await waitFor(() => expect(start).toHaveBeenCalledTimes(1))
  expect(start.mock.lastCall?.[1]).toMatchObject({ portwatch: 'series-s', short: false, variants: [] })
})
