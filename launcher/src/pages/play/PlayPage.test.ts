import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync, tick } from 'svelte'
import { compile } from 'svelte/compiler'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import type { Bootstrap, Config, Hardware, PrepareState, RecommendReport } from '../../lib/backend/types'
import { i18n } from '../../lib/i18n/index.svelte'
import { gameRecommendation } from '../../lib/state/gameRecommendation'
import { processStatus, testBackend, type TestBackendOptions } from '../../lib/state/fixtures/testBackend'
import { createMotionEnv, type MotionEnv } from '../../lib/state/motion.svelte'
import type { Stores } from '../../lib/state/stores'
import Headline from './Headline.svelte'
import Logo from './Logo.svelte'

function env(reduced: boolean): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer: () => () => {},
    listen: () => () => {},
    visible: () => true,
    focused: () => Promise.resolve(true),
    onFocusChanged: () => Promise.resolve(() => {}),
    reducedMotion: () => ({ matches: reduced, onChange: () => () => {} }),
    minimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
  }
}

let stores: Stores
let paused = true

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  // PC SETUP was opened once on this PC already: the app starts on PLAY (the first opening has its own tests).
  paused = true
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockImplementation(() => {
    paused = false
    return Promise.resolve()
  })
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {
    paused = true
  })
  Object.defineProperty(HTMLMediaElement.prototype, 'paused', { configurable: true, get: () => paused })
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
  Reflect.deleteProperty(HTMLMediaElement.prototype, 'paused')
  Reflect.deleteProperty(Element.prototype, 'animate')
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
})

interface Options extends TestBackendOptions {
  reduced?: boolean
}

/** The app on a test backend (reduced motion: no intro, no animation), past its start, on PLAY. */
async function start(options: Options = {}) {
  const t = testBackend(options)
  render(App, {
    backend: t.backend,
    motionEnv: env(options.reduced ?? true),
    onready: (s: Stores) => {
      stores = s
    },
  })
  await screen.findByRole('tablist')
  await waitFor(() => expect(stores.hardware.current).not.toBeNull())
  return t
}

const gpu = (name: string): Partial<TestBackendOptions['commands']> => ({
  hardwareInfo: () =>
    Promise.resolve<Hardware>({ gpu: name, vramBytes: 1, logicalCores: 8, os: 'Windows', driver: '1' }),
})

const headline = () => screen.getByRole('heading', { level: 2 })
const playButton = () => document.querySelector('button.play') as HTMLButtonElement
const under = () => screen.getByTestId('under-line')

/** A run's status as the backend sends it. */
const compiling = (phase: 'shaders' | 'pipelines', done: number, total: number, left = 120) =>
  processStatus({ kind: 'play', message: `@${phase} ${left}`, done, total })

async function toPlaying(t: Awaited<ReturnType<typeof start>>) {
  t.emit.status(processStatus({ message: 'Starting Play' }))
  t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
  flushSync()
  await waitFor(() => expect(stores.run.state.kind).toBe('playing'))
}

const failed = (patch: Partial<Parameters<typeof processStatus>[0]> = {}) =>
  processStatus({
    active: false,
    failed: true,
    message: 'The game stopped (sample).',
    reason: 'device_lost',
    playedSecs: 14 * 60,
    ...patch,
  })

describe('the screens', () => {
  test('ready: "Ready", PLAY, no status line, the summary and Change', async () => {
    await start()
    expect(headline()).toHaveTextContent('Ready')
    expect(playButton()).toHaveTextContent('PLAY')
    expect(screen.queryByTestId('status-line')).not.toBeInTheDocument()
    expect(under()).toHaveTextContent(/^Series X · 1080p/)
    expect(within(under()).getByRole('button', { name: 'Change' })).toBeInTheDocument()
  })

  test('update ready looks like ready', async () => {
    await start({ scenario: 'update-ready' })
    expect(headline()).toHaveTextContent('Ready')
    expect(playButton()).toHaveTextContent('PLAY')
  })

  test('first start: "(Not) ready", the reason and "Compile only"', async () => {
    await start({ scenario: 'first-start' })
    expect(headline()).toHaveTextContent('(Not) ready')
    expect(headline().querySelector('.w.not')).toHaveTextContent('(Not)')
    expect(playButton()).toHaveTextContent('PLAY')
    const line = screen.getByTestId('status-line')
    expect(line).toHaveTextContent('Shaders not compiled')
    expect(within(line).getByRole('button', { name: 'Compile only' })).toBeInTheDocument()
  })

  test('first start, PLAY pressed: "(Not) ready" and step 1 at once, before the backend reports any progress', async () => {
    const t = await start({ scenario: 'first-start' })
    await userEvent.setup().click(playButton())
    t.emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    t.emit.status(processStatus({ kind: 'play', message: '@note First start with this pipeline list (sample).' }))
    flushSync()
    expect(stores.run.state.kind).toBe('starting')
    expect(headline()).toHaveTextContent('(Not) ready')
    expect(headline()).not.toHaveTextContent('Launching')
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps[0]).toHaveTextContent('Shaders')
    expect(steps[0]).toHaveClass('on')
  })

  test('new driver, PLAY pressed: "(Not) ready" with the pipelines step at once', async () => {
    const t = await start({ scenario: 'new-driver' })
    await userEvent.setup().click(playButton())
    t.emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    flushSync()
    expect(headline()).toHaveTextContent('(Not) ready')
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps).toHaveLength(1)
    expect(steps[0]).toHaveTextContent('Pipelines')
    expect(steps[0]).toHaveClass('on')
  })

  // prepare_state answers unknown for a new leonida.exe alone, an older launcher's record, or an identity part it could
  // not read (all three reach the page as the same `unknown`): the game may compile first, or not.
  test('unknown: "Ready", a neutral line that the game may still compile, "Compile only", and PLAY', async () => {
    const t = await start({ scenario: 'may-compile' })
    expect(headline()).toHaveTextContent(/^Ready$/)
    expect(headline().querySelector('.w.not')).toBeNull()
    expect(playButton()).toHaveTextContent('PLAY')
    const line = screen.getByTestId('status-line')
    expect(line).toHaveTextContent('The game may still compile before it opens.')
    // Neutral: not the first start's pink dot.
    expect(line.querySelector('.st')).toHaveClass('neutral')
    expect(under()).toHaveTextContent(/^Series X · 1080p/)
    await userEvent.setup().click(within(line).getByRole('button', { name: 'Compile only' }))
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('shaders')
  })

  test('unknown: PLAY still starts the game', async () => {
    const t = await start({ scenario: 'may-compile' })
    await userEvent.setup().click(playButton())
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('play')
  })

  test('unknown in French', async () => {
    await start({ scenario: 'may-compile', bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }) })
    expect(headline()).toHaveTextContent(/^Prêt$/)
    const line = screen.getByTestId('status-line')
    expect(line).toHaveTextContent('Le jeu peut encore compiler avant de s’ouvrir.')
    expect(within(line).getByRole('button', { name: 'Compiler sans jouer' })).toBeInTheDocument()
  })

  test('the first start keeps its own look', async () => {
    await start({ scenario: 'first-start' })
    expect(screen.getByTestId('status-line').querySelector('.st')).not.toHaveClass('neutral')
  })

  test('new driver: its own reason', async () => {
    await start({ scenario: 'new-driver' })
    expect(headline()).toHaveTextContent('(Not) ready')
    expect(screen.getByTestId('status-line')).toHaveTextContent('Driver or Direct3D changed: shaders to recompile')
  })

  test('first run: "Welcome", the two steps instead of the PLAY button and the under line', async () => {
    await start({ scenario: 'first-run' })
    expect(headline()).toHaveTextContent('Welcome')
    expect(playButton()).toBeNull()
    expect(screen.getByTestId('first-run')).toBeInTheDocument()
    expect(screen.queryByTestId('under-line')).not.toBeInTheDocument()
  })

  test('compiling the shaders: two steps, the first on, the count and the time left', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('shaders', 12191, 26503, 120))
    flushSync()
    expect(headline()).toHaveTextContent('(Not) ready')
    expect(playButton()).toHaveTextContent('COMPILING 46%')
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps).toHaveLength(2)
    expect(steps[0]).toHaveTextContent('Shaders')
    expect(steps[0]).toHaveClass('on')
    expect(steps[1]).toHaveTextContent('Pipelines')
    expect(steps[1]).not.toHaveClass('on')
    expect(under()).toHaveTextContent('12,191 / 26,503 shaders translated')
    expect(under()).toHaveTextContent('about 2 min')
    expect(within(screen.getByTestId('status-line')).queryByRole('button', { name: 'Compile only' })).toBeNull()
  })

  test('compiling the pipelines: step one is done, the count says pipelines compiled', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('pipelines', 40468, 94112, 30))
    flushSync()
    expect(playButton()).toHaveTextContent('COMPILING 43%')
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps[0]).toHaveClass('done')
    expect(steps[1]).toHaveClass('on')
    expect(under()).toHaveTextContent('40,468 / 94,112 pipelines compiled')
    expect(under()).toHaveTextContent('about 30 s')
  })

  test('a compile says that an idle card is normal and that a stop loses nothing; no other screen does', async () => {
    const t = await start({ scenario: 'first-start' })
    expect(screen.queryByTestId('compile-note')).not.toBeInTheDocument()
    for (const step of ['shaders', 'pipelines'] as const) {
      t.emit.status(compiling(step, 10, 100, 0))
      flushSync()
      expect(screen.getByTestId('compile-note')).toHaveTextContent(
        'The processor does this work: an idle graphics card is normal. If you stop, what is done is kept.',
      )
    }
  })

  test('the time left not known yet (0 s): the count alone, no "about 1 s"', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('pipelines', 12, 94112, 0))
    flushSync()
    expect(under()).toHaveTextContent('12 / 94,112 pipelines compiled')
    expect(under()).not.toHaveTextContent('about')
    // Known: it comes back.
    t.emit.status(compiling('pipelines', 200, 94112, 1500))
    flushSync()
    expect(under()).toHaveTextContent('about 25 min')
  })

  test('the step under way is the current one for a screen reader (aria-current), the others are not', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('shaders', 12191, 26503, 120))
    flushSync()
    let steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps[0]).toHaveAttribute('aria-current', 'step')
    expect(steps[1]).not.toHaveAttribute('aria-current')
    t.emit.status(compiling('pipelines', 40468, 94112, 30))
    flushSync()
    steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps[0]).not.toHaveAttribute('aria-current')
    expect(steps[1]).toHaveAttribute('aria-current', 'step')
  })

  test('a new driver compiles one step', async () => {
    const t = await start({ scenario: 'new-driver' })
    t.emit.status(compiling('pipelines', 10, 100, 30))
    flushSync()
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps).toHaveLength(1)
    expect(steps[0]).toHaveTextContent('Pipelines')
    expect(steps[0]).toHaveClass('on')
  })

  // The game reads its translated shaders back first (a new driver keeps them): that phase is the start of the one
  // step, not a shaders step of its own (made-up counts).
  test('a new driver’s shaders phase shows as the start of its one step: no shaders chip, count or fade', async () => {
    const t = await start({ scenario: 'new-driver' })
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.status(compiling('shaders', 400, 1000, 3))
    flushSync()
    const chip = screen.getByTestId('status-chip')
    expect(chip).toHaveTextContent('Compiling pipelines')
    expect(chip).not.toHaveTextContent(/shaders|%/)
    const steps = within(screen.getByTestId('status-line')).getAllByRole('listitem')
    expect(steps.map((step) => step.textContent)).toEqual(['1Pipelines'])
    expect(steps[0]).toHaveClass('on')
    expect(playButton()).not.toHaveTextContent('%')
    expect(under()).not.toHaveTextContent('shaders translated')
    expect((headline().querySelector('.w.not') as HTMLElement).style.opacity).toBe('1')
    t.emit.status(compiling('pipelines', 500, 2000, 30))
    flushSync()
    expect(chip).toHaveTextContent('Compiling pipelines · 25%')
    expect(under()).toHaveTextContent('500 / 2,000 pipelines compiled')
  })

  test('starting: "Launching", LAUNCHING and the window line', async () => {
    const t = await start()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(headline()).toHaveTextContent('Launching')
    expect(playButton()).toHaveTextContent('LAUNCHING')
    expect(under()).toHaveTextContent('Opening the game window')
  })

  test('playing: "Playing", STOP, the session time and the link to the settings for next start', async () => {
    const t = await start()
    await toPlaying(t)
    expect(headline()).toHaveTextContent('Playing')
    expect(playButton()).toHaveTextContent('STOP')
    expect(under()).toHaveTextContent('Session 0:00')
    expect(within(under()).getByRole('button', { name: 'Settings for next start' })).toBeInTheDocument()
  })

  test('a game that failed with mods offers to play without them, and the line under PLAY says it from then on', async () => {
    const t = await start()
    await toPlaying(t)
    t.emit.status(failed({ mods: ['SampleHook'] }))
    await userEvent.setup().click(await screen.findByRole('button', { name: 'Play without mods' }))
    expect(stores.settings.config.launch.withoutMods).toBe(true)
    expect(screen.queryByRole('button', { name: 'Play without mods' })).toBeNull()
    expect(screen.getByTestId('under-line')).toHaveTextContent('Without mods')
  })

  test('failed: "Ready" again, with the crash notice', async () => {
    const t = await start()
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    expect(headline()).toHaveTextContent('Ready')
    expect(playButton()).toHaveTextContent('PLAY')
    expect(screen.getByRole('alert')).toHaveTextContent('The game closed unexpectedly')
    expect(screen.queryByRole('button', { name: 'Play without mods' }), 'it had none').toBeNull()
  })

  test('stopping: "Stopping" and a disabled button', async () => {
    const t = await start({ commands: { stopProcess: () => new Promise<void>(() => {}) } })
    await toPlaying(t)
    await userEvent.setup().click(playButton())
    expect(headline()).toHaveTextContent('Stopping')
    expect(playButton()).toBeDisabled()
  })
})

describe('PC SETUP problems on the status line', () => {
  const problem = (id: string, title: string, status: 'warn' | 'bad' | 'info' = 'warn') => ({
    id,
    title,
    status,
    detail: '',
    admin: false,
    reboot: false,
  })
  // Ids no check of pcsetup.rs has: the titles stay as given.
  const checks = [problem('sample_a', 'Page file', 'bad'), problem('sample_b', 'Display driver', 'info')]
  const twoChecks = [...checks, problem('sample_c', 'Video memory')]
  const line = () => screen.getByTestId('status-line')

  test('ready: how many (the badge’s count), which in the title, and PC Setup opens that page', async () => {
    await start({ scenario: 'setup-problems' })
    await waitFor(() => expect(line()).toHaveTextContent('2 things to fix'))
    expect(within(line()).getByTitle('Video memory, Page file')).toBeInTheDocument()
    expect(screen.getByTestId('setup-badge')).toHaveTextContent('2')
    expect(headline()).toHaveTextContent('Ready')
    await userEvent.setup().click(within(line()).getByRole('button', { name: 'PC Setup' }))
    expect(await screen.findByRole('heading', { name: 'PC Setup' })).toBeInTheDocument()
  })

  const dlss = { id: 'dlss', title: 'DLSS', detail: '', folder: 'dlss', status: 'Missing' as const }
  const dlssMissing = {
    pcChecks: () => Promise.resolve(checks),
    runtimeStatus: () => Promise.resolve([{ ...dlss, missing: [], mismatched: [] }]),
    // The launcher's own install at start failed (offline).
    installRuntimes: () => Promise.reject(new Error('offline')),
  }

  test('a missing runtime package the launcher could not install counts and is named, as in the badge', async () => {
    await start({ commands: { ...dlssMissing, ...gpu('NVIDIA GeForce RTX 4070') } })
    await waitFor(() => expect(line()).toHaveTextContent('2 things to fix'))
    expect(within(line()).getByTitle("Page file, Mandy's components")).toBeInTheDocument()
    expect(screen.getByTestId('setup-badge')).toHaveTextContent('2')
  })

  test('a package this card does not use does not count: a missing DLSS on an AMD card', async () => {
    await start({ commands: { ...dlssMissing, ...gpu('AMD Radeon RX 7900 XTX') } })
    await waitFor(() => expect(line()).toHaveTextContent('To fix: Page file'))
    expect(screen.getByTestId('setup-badge')).toHaveTextContent('1')
  })

  test('another profile than the advised one is the player’s choice: no line and no badge', async () => {
    const advice = { ...problem('preset', 'Settings for your VRAM', 'info'), fix: 'Apply recommended' }
    await start({ commands: { pcChecks: () => Promise.resolve([advice]) } })
    await waitFor(() => expect(stores.setup.checks).toHaveLength(1))
    expect(headline()).toHaveTextContent('Ready')
    expect(screen.queryByTestId('status-line')).not.toBeInTheDocument()
    expect(screen.queryByTestId('setup-badge')).not.toBeInTheDocument()
  })

  test('update ready shows it too', async () => {
    await start({ scenario: 'update-ready', commands: { pcChecks: () => Promise.resolve(twoChecks) } })
    await waitFor(() => expect(stores.screen).toBe('update-ready'))
    await waitFor(() => expect(line()).toHaveTextContent('2 things to fix'))
  })

  test('after a failed run it shows too', async () => {
    const t = await start({ commands: { pcChecks: () => Promise.resolve(twoChecks) } })
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.status(failed())
    await waitFor(() => expect(stores.screen).toBe('failed'))
    await waitFor(() => expect(line()).toHaveTextContent('2 things to fix'))
  })

  test.each(['first-start', 'new-driver'] as const)(
    '%s keeps its compile reason: it says what PLAY will do',
    async (scenario) => {
      await start({ scenario, commands: { pcChecks: () => Promise.resolve(twoChecks) } })
      await waitFor(() => expect(stores.setup.checks).toHaveLength(3))
      expect(within(line()).getByRole('button', { name: 'Compile only' })).toBeInTheDocument()
      expect(line()).not.toHaveTextContent('to fix')
    },
  )

  test('one problem in French: the singular, and the no-break space before the colon', async () => {
    await start({
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
      commands: { pcChecks: () => Promise.resolve(checks) },
    })
    await waitFor(() => expect(line().textContent).toContain('À corriger\u00a0: Page file'))
    expect(within(line()).getByRole('button', { name: 'Configuration PC' })).toBeInTheDocument()
  })

  test('nothing to fix: no line', async () => {
    await start({ commands: { pcChecks: () => Promise.resolve([problem('sample_b', 'Display driver', 'info')]) } })
    await waitFor(() => expect(stores.setup.checks).toHaveLength(1))
    expect(screen.queryByTestId('status-line')).not.toBeInTheDocument()
  })
})

describe('how many people are in game', () => {
  const counting = (config: Partial<Config> = {}) => ({
    bootstrap: (b: Bootstrap) => ({ ...b, liveCount: true, config: { ...b.config, ...config } }),
  })

  test('is under the headline where PLAY is offered, and not while a game runs', async () => {
    const t = await start(counting())
    expect(await screen.findByTestId('players-now')).toHaveTextContent('1,284 players in game now')
    t.emit.status(processStatus({ message: 'Starting Play' }))
    await waitFor(() => expect(screen.queryByTestId('players-now')).not.toBeInTheDocument())
  })

  test('without an answer, or for a player who does not count their games, there is nothing', async () => {
    const playersNow = vi.fn(() => Promise.resolve(null))
    await start({ ...counting(), commands: { playersNow } })
    await waitFor(() => expect(playersNow).toHaveBeenCalledTimes(1))
    expect(screen.queryByTestId('players-now')).not.toBeInTheDocument()
    cleanup()
    playersNow.mockClear()
    await start({ ...counting({ countPlays: false }), commands: { playersNow } })
    await waitFor(() => expect(stores.settings.config.countPlays).toBe(false))
    expect(playersNow).not.toHaveBeenCalled()
  })
})

describe('while runtime packages install', () => {
  const missing = (id: string) => ({
    id,
    title: id,
    detail: '',
    folder: id,
    status: 'Missing' as const,
    missing: [],
    mismatched: [],
  })
  /** A package missing at start, whose install (the launcher's own) waits for `finish`. */
  function installing(scenario: TestBackendOptions['scenario'] = 'ready') {
    let finish: () => void = () => {}
    const options: TestBackendOptions = {
      scenario,
      commands: {
        runtimeStatus: () => Promise.resolve([missing('agility')]),
        installRuntimes: () =>
          new Promise((resolve) => (finish = () => resolve([{ ...missing('agility'), status: 'Verified' }]))),
      },
    }
    return { options, finish: () => finish() }
  }

  test('PLAY waits and the under line says what installs; PLAY comes back when it is done (legacy runtimeBusy)', async () => {
    const run = installing()
    const t = await start(run.options)
    await waitFor(() => expect(stores.runtimes.busy).toBe(true))
    expect(playButton()).toBeDisabled()
    expect(under()).toHaveTextContent('Installing agility…')
    await userEvent.setup().click(playButton())
    expect(t.calls.startProcess).toBeUndefined()
    run.finish()
    await waitFor(() => expect(playButton()).toBeEnabled())
    expect(under()).toHaveTextContent(/^Series X · 1080p/)
  })

  test('Compile only waits too', async () => {
    const run = installing('first-start')
    const t = await start(run.options)
    await waitFor(() => expect(stores.runtimes.busy).toBe(true))
    const compileOnly = within(screen.getByTestId('status-line')).getByRole('button', { name: 'Compile only' })
    expect(compileOnly).toBeDisabled()
    await userEvent.setup().click(compileOnly)
    expect(t.calls.startProcess).toBeUndefined()
    run.finish()
    await waitFor(() => expect(compileOnly).toBeEnabled())
  })

  test('Compile only is there for the native engine too, and prepares without a game', async () => {
    const t = await start({ scenario: 'first-start' })
    stores.settings.config.launch.engine = 'native'
    flushSync()
    const line = within(screen.getByTestId('status-line'))
    await userEvent.setup().click(line.getByRole('button', { name: 'Compile only' }))
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[0]).toMatchObject({ launch: { engine: 'native' } })
    expect(t.calls.startProcess?.[0]?.[1]).toBe('shaders')
  })
})

describe('the buttons', () => {
  test('PLAY starts the game', async () => {
    const t = await start()
    await userEvent.setup().click(playButton())
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('play')
  })

  test('PLAY on a first start also starts the game (it compiles, then plays)', async () => {
    const t = await start({ scenario: 'first-start' })
    await userEvent.setup().click(playButton())
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('play')
  })

  test('"Compile only" calls run.prepare: a shaders run, not a game', async () => {
    const t = await start({ scenario: 'first-start' })
    await userEvent.setup().click(screen.getByRole('button', { name: 'Compile only' }))
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('shaders')
  })

  test('"Cancel" calls run.stop', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('shaders', 100, 1000))
    flushSync()
    await userEvent.setup().click(screen.getByRole('button', { name: 'Cancel' }))
    expect(t.calls.stopProcess).toHaveLength(1)
  })

  describe('between "Starting Play" and the first progress of a compile', () => {
    async function inTheGap() {
      const t = await start({ scenario: 'first-start', commands: { stopProcess: () => new Promise<void>(() => {}) } })
      await userEvent.setup().click(playButton())
      t.emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
      flushSync()
      expect(stores.run.state.kind).toBe('starting')
      expect(stores.screen).toBe('compiling-shaders')
      return t
    }

    test('the under line says it is preparing, with Cancel, until the progress comes', async () => {
      const t = await inTheGap()
      expect(under()).toHaveTextContent(/^Preparing…\s*Cancel$/)
      t.emit.status(compiling('shaders', 60, 300))
      flushSync()
      expect(under()).toHaveTextContent('60 / 300 shaders translated')
      expect(under()).not.toHaveTextContent('Preparing…')
    })

    test.each([
      ['the PLAY button', () => playButton()],
      ['Cancel', () => within(under()).getByRole('button', { name: 'Cancel' })],
    ])('%s stops the run there', async (_name, target) => {
      const t = await inTheGap()
      // Past the double click of the start press: PlayButton ignores a stop within 500 ms of it.
      const real = performance.now.bind(performance)
      vi.spyOn(performance, 'now').mockImplementation(() => real() + 600)
      await userEvent.setup().click(target())
      expect(t.calls.stopProcess).toHaveLength(1)
      expect(stores.run.state.kind).toBe('stopping')
    })
  })

  test('the PLAY button while compiling cancels too', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(compiling('shaders', 100, 1000))
    flushSync()
    await userEvent.setup().click(playButton())
    expect(t.calls.stopProcess).toHaveLength(1)
  })

  test('STOP while playing calls run.stop', async () => {
    const t = await start()
    await toPlaying(t)
    await userEvent.setup().click(playButton())
    expect(t.calls.stopProcess).toHaveLength(1)
  })

  test('a refused stop shows its reason once, stays one through tab changes, and dismissing it clears it for good', async () => {
    const t = await start({ commands: { stopProcess: () => Promise.reject('Windows refused (sample).') } })
    await toPlaying(t)
    const user = userEvent.setup()
    await user.click(playButton())
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({
      tone: 'error',
      title: 'The last request was refused',
      body: 'Windows refused (sample).',
    })
    await user.click(screen.getByRole('tab', { name: 'Log' }))
    await user.click(screen.getByRole('tab', { name: 'Play' }))
    expect(stores.notices.items).toHaveLength(1)
    await user.click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(stores.run.error).toBeNull()
    expect(stores.notices.items).toHaveLength(0)
    await user.click(screen.getByRole('tab', { name: 'Log' }))
    await user.click(screen.getByRole('tab', { name: 'Play' }))
    expect(stores.notices.items).toHaveLength(0)
  })

  test('a refused request’s notice says the backend’s text in the language when its table has it', async () => {
    const english = 'Choose the game folder in Settings → Game & Paths first.'
    const t = await start({
      commands: { stopProcess: () => Promise.reject(english) },
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
    })
    await toPlaying(t)
    await userEvent.setup().click(playButton())
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]?.body).toBe('Choisis d’abord le dossier du jeu dans Réglages → Jeu et dossiers.')
  })

  test('PLAY waits while an NVIDIA profile run is active, as the other operations do', async () => {
    const t = await start()
    t.emit.status(processStatus({ kind: 'profile', message: 'Applying NVIDIA shader profile' }))
    flushSync()
    expect(playButton()).toBeDisabled()
    await userEvent.setup().click(playButton())
    expect(t.calls.startProcess).toBeUndefined()
    t.emit.status(processStatus({ kind: 'profile', active: false, message: '' }))
    flushSync()
    expect(playButton()).toBeEnabled()
  })

  test('Compile only waits while an NVIDIA profile run is active, as PLAY does, and starts nothing', async () => {
    const t = await start({ scenario: 'first-start' })
    t.emit.status(processStatus({ kind: 'profile', message: 'Applying NVIDIA shader profile' }))
    flushSync()
    const compileOnly = within(screen.getByTestId('status-line')).getByRole('button', { name: 'Compile only' })
    expect(compileOnly).toBeDisabled()
    await userEvent.setup().click(compileOnly)
    expect(t.calls.startProcess).toBeUndefined()
    t.emit.status(processStatus({ kind: 'profile', active: false, message: '' }))
    flushSync()
    expect(compileOnly).toBeEnabled()
  })
})

describe('a refused start', () => {
  const refusal = 'An operation is already running'

  test('is not a crash: "Could not start the game" with the backend’s reason, and the chip does not say the last run failed', async () => {
    await start({ commands: { startProcess: () => Promise.reject(refusal) } })
    await userEvent.setup().click(playButton())
    const notice = await screen.findByRole('alert')
    expect(notice).toHaveTextContent('Could not start the game')
    expect(notice).not.toHaveTextContent('The game closed unexpectedly')
    expect(notice).toHaveTextContent(refusal)
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Not started')
    expect(screen.getByTestId('status-chip')).not.toHaveTextContent('Last run failed')
  })

  test('in French too', async () => {
    await start({
      commands: { startProcess: () => Promise.reject(refusal) },
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
    })
    await userEvent.setup().click(playButton())
    expect(await screen.findByRole('alert')).toHaveTextContent('Impossible de lancer le jeu')
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Non lancé')
  })

  test('without a reason from the backend it says none was given, not a crash sentence', async () => {
    await start({ commands: { startProcess: () => Promise.reject('') } })
    await userEvent.setup().click(playButton())
    const notice = await screen.findByRole('alert')
    expect(notice).toHaveTextContent('Could not start the game')
    expect(notice).toHaveTextContent('No reason was given. The log may say more.')
    expect(notice).not.toHaveTextContent('The game closed with an error.')
  })

  // config.rs NOT_SET, as the backend sends it.
  const notSet =
    'Your game folder is not set. Choose it in Settings → Game & Paths: the folder that contains game_scarlett_master.exe.'

  test('for a path never chosen it says which one and opens Settings › Game & Paths', async () => {
    await start({ commands: { startProcess: () => Promise.reject(notSet) } })
    const user = userEvent.setup()
    await user.click(playButton())
    const notice = await screen.findByRole('alert')
    expect(notice).toHaveTextContent(notSet)
    expect(within(notice).queryByRole('button', { name: 'Export logs' })).toBeNull()
    await user.click(within(notice).getByRole('button', { name: 'Open Settings' }))
    const nav = await screen.findByRole('navigation', { name: 'Settings sections' })
    expect(within(nav).getByRole('button', { name: 'Game & Paths' })).toHaveAttribute('aria-current', 'page')
  })

  test('for a path never chosen, in Russian too', async () => {
    await start({
      commands: { startProcess: () => Promise.reject(notSet) },
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'ru' } }),
    })
    await userEvent.setup().click(playButton())
    const notice = await screen.findByRole('alert')
    expect(notice).toHaveTextContent('Папка игры не указана. Выберите её: Настройки → Игра и папки.')
    expect(within(notice).getByRole('button', { name: 'Открыть настройки' })).toBeInTheDocument()
  })

  test('for any other reason it offers the console and the logs only', async () => {
    await start({ commands: { startProcess: () => Promise.reject(refusal) } })
    await userEvent.setup().click(playButton())
    const notice = await screen.findByRole('alert')
    expect(within(notice).queryByRole('button', { name: 'Open Settings' })).toBeNull()
    expect(within(notice).getByRole('button', { name: 'Export logs' })).toBeInTheDocument()
  })

  test('a refused Compile only says the compile could not start, not the game', async () => {
    await start({ scenario: 'first-start', commands: { startProcess: () => Promise.reject(refusal) } })
    await userEvent
      .setup()
      .click(within(screen.getByTestId('status-line')).getByRole('button', { name: 'Compile only' }))
    const notice = await screen.findByRole('alert')
    expect(notice).toHaveTextContent('Could not start the compile')
    expect(notice).not.toHaveTextContent('Could not start the game')
    expect(notice).toHaveTextContent(refusal)
  })

  test('a refused Compile only in French too', async () => {
    await start({
      scenario: 'first-start',
      commands: { startProcess: () => Promise.reject(refusal) },
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
    })
    await userEvent
      .setup()
      .click(within(screen.getByTestId('status-line')).getByRole('button', { name: 'Compiler sans jouer' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Impossible de lancer la compilation')
  })

  // German says "Kompilieren" in every compile text (failed, skipped, could not start): the title says it too.
  test('a refused Compile only in German too, with the word the other compile texts use', async () => {
    await start({
      scenario: 'first-start',
      commands: { startProcess: () => Promise.reject(refusal) },
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'de' } }),
    })
    await userEvent
      .setup()
      .click(within(screen.getByTestId('status-line')).getByRole('button', { name: 'Nur kompilieren' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Das Kompilieren konnte nicht gestartet werden')
  })

  test('a crash keeps its own title and chip', async () => {
    const t = await start()
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    expect(screen.getByRole('alert')).toHaveTextContent('The game closed unexpectedly')
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Last run failed')
  })
})

describe('the pipelines state during a first start', () => {
  test('once the backend records the list as made, the game’s exit shows "Ready" at once, not "(Not) ready" while prepare_status answers', async () => {
    let answer: () => Promise<{ state: PrepareState }> = () => Promise.resolve({ state: 'not_prepared' })
    const t = await start({ scenario: 'first-start', commands: { prepareStatus: () => answer() } })
    await userEvent.setup().click(playButton())
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.status(compiling('pipelines', 900, 1000))
    flushSync()
    expect(headline()).toHaveTextContent('(Not) ready')
    // "The pipeline list is made": the backend writes the record and says so with launcher-stats.
    answer = () => Promise.resolve({ state: 'prepared' })
    t.emit.stats({
      preparedFor: {
        exeSha256: 'a'.repeat(64),
        gpu: 'Sample GPU 12 GB',
        driver: '999.99',
        cacheDir: 'C:\\Example',
        direct3d: '',
      },
    })
    await waitFor(() => expect(stores.prepare.state).toBe('prepared'))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
    // The read at the run's end takes its time: what PLAY shows meanwhile is what it knew.
    answer = () => new Promise(() => {})
    t.emit.status(processStatus({ active: false, message: '' }))
    flushSync()
    expect(stores.run.state.kind).toBe('ready')
    expect(headline()).toHaveTextContent('Ready')
    expect(headline().querySelector('.w.not')).toBeNull()
  })
})

describe('the crash notice', () => {
  async function crash(patch: Partial<Parameters<typeof processStatus>[0]>, playFirst = true, options: Options = {}) {
    const t = await start(options)
    if (playFirst) await toPlaying(t)
    else t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.status(failed(patch))
    flushSync()
    return t
  }

  test('device_lost after 14 min, in English', async () => {
    await crash({})
    const notice = screen.getByRole('alert')
    expect(notice).toHaveTextContent('The game closed unexpectedly')
    expect(notice).toHaveTextContent('The graphics driver reset (0x887A0005). It closed after 14 minutes of play.')
  })

  test('device_lost after 14 min, in French', async () => {
    await crash({}, true, { bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }) })
    const notice = screen.getByRole('alert')
    expect(notice).toHaveTextContent('Le jeu s’est fermé de façon inattendue')
    expect(notice.textContent).toContain(
      'Le pilote graphique s’est réinitialisé (0x887A0005). Il s’est fermé après 14\u00a0minutes de jeu.',
    )
  })

  test('a game Windows closed for not responding says why, and prepares the shaders on a press', async () => {
    const t = await crash({ reason: 'not_responding', message: 'Windows closed the game (sample).', playedSecs: 85 })
    const notice = screen.getByRole('alert')
    expect(notice).toHaveTextContent('Windows closed the game because it had stopped responding (0xCFFFFFFF)')
    await fireEvent.click(within(notice).getByRole('button', { name: 'Compile only' }))
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('shaders')
  })

  test('a game of the native engine closed for not responding does not send to the shaders of the usual one', async () => {
    await crash({ reason: 'not_responding', message: 'Windows closed the game (sample).', native: true })
    const notice = screen.getByRole('alert')
    expect(notice).toHaveTextContent('had stopped responding (0xCFFFFFFF). Send the report, and go back to Stable')
    expect(notice).not.toHaveTextContent('Compile only')
    expect(within(notice).queryByRole('button', { name: 'Compile only' })).toBeNull()
  })

  test('no other crash offers the shaders', async () => {
    await crash({})
    expect(within(screen.getByRole('alert')).queryByRole('button', { name: 'Compile only' })).toBeNull()
  })

  test('under a minute of play, no minutes', async () => {
    await crash({ playedSecs: 59 })
    expect(screen.getByRole('alert')).not.toHaveTextContent('of play')
  })

  test('exactly a minute says 1 minute', async () => {
    await crash({ playedSecs: 60 })
    expect(screen.getByRole('alert')).toHaveTextContent('after 1 minute of play')
  })

  test('a run that never reached playing says no minutes, whatever playedSecs is', async () => {
    await crash({ playedSecs: 900 }, false)
    expect(screen.getByRole('alert')).not.toHaveTextContent('of play')
  })

  test('an unknown time says no minutes', async () => {
    await crash({ playedSecs: null })
    expect(screen.getByRole('alert')).not.toHaveTextContent('of play')
  })

  test('the minutes are those of this run: a later run that fails early shows none', async () => {
    const t = await crash({})
    stores.run.dismiss()
    flushSync()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.status(failed({ playedSecs: 900 }))
    flushSync()
    expect(screen.getByRole('alert')).not.toHaveTextContent('of play')
  })

  test('minutes are shown when playing was reached while another page was showing', async () => {
    const t = await start()
    const user = userEvent.setup()
    await user.click(screen.getByRole('tab', { name: 'Log' }))
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    await user.click(screen.getByRole('tab', { name: 'Play' }))
    expect(screen.getByRole('alert')).toHaveTextContent('It closed after 14 minutes of play.')
  })

  test('a failure with the reason "other" keeps the backend’s own message', async () => {
    await crash({ reason: 'other', message: 'Game Assertion (0x80000003): verify your files.' })
    expect(screen.getByRole('alert')).toHaveTextContent('Game Assertion (0x80000003): verify your files.')
  })

  test('a failure with the reason "other" shows the backend’s message in the language when its table has it', async () => {
    const english =
      'This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).'
    await crash({ reason: 'other', message: english }, true, {
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
    })
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Ce PC a plusieurs GPU. Windows peut lancer le jeu sur le GPU intégré (très lent, ou plantages 0xC0000409).',
    )
  })

  test('a shader preparation that crashed with an access violation has its own advice', async () => {
    const t = await start()
    t.emit.status(processStatus({ kind: 'shaders', message: '@shaders 10', done: 1, total: 9 }))
    t.emit.status(failed({ kind: 'shaders', reason: 'access_violation', playedSecs: null }))
    flushSync()
    expect(screen.getByRole('alert')).toHaveTextContent('Shader preparation crashed (0xC0000005). Press PLAY again')
  })

  test('"Open the log" goes to the console page', async () => {
    await crash({})
    await userEvent.setup().click(screen.getByRole('button', { name: 'Open the log' }))
    expect(screen.getByRole('tab', { name: 'Log' })).toHaveAttribute('aria-selected', 'true')
  })

  test('"Open the log" reaches the console panel through navigate, not by clicking the top bar tab', async () => {
    await crash({})
    const tabClicks = vi.spyOn(HTMLButtonElement.prototype, 'click')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Open the log' }))
    await waitFor(() => expect(screen.getByRole('tabpanel')).toHaveAttribute('data-for', 'console'))
    expect(tabClicks).not.toHaveBeenCalled()
  })

  test('"Export logs" calls setup.saveLogs, and the store’s own notice says where', async () => {
    const t = await crash({})
    await userEvent.setup().click(screen.getByRole('button', { name: 'Export logs' }))
    await waitFor(() => expect(t.calls.saveLogs).toHaveLength(1))
    await waitFor(() => expect(stores.notices.items.some((n) => n.title.includes('sample.zip'))).toBe(true))
    expect(stores.notices.items.filter((n) => n.title.includes('sample.zip'))).toHaveLength(1)
  })

  test('a failed export adds no notice of the page’s own (the store raised the error)', async () => {
    const t = await crash({})
    t.backend.commands.saveLogs = () => Promise.reject('disk full')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Export logs' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]?.tone).toBe('error')
  })

  test('the cross hands the focus to the PLAY button (the notice and its focused cross go away)', async () => {
    await crash({})
    await userEvent.setup().click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(playButton()).toHaveFocus()
  })

  test('the cross dismisses it: run.dismiss, back to ready', async () => {
    await crash({})
    await userEvent.setup().click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(stores.run.state.kind).toBe('ready')
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})

describe('the game recommendation on PLAY', () => {
  test('is not shown and not asked for, even when leonida.exe has one for a new install', async () => {
    const recommend = vi.fn(() =>
      Promise.resolve({
        new_install: true,
        answer: null,
        changes: 3,
        hardware: { summary: 'NVIDIA GeForce RTX 4070 Laptop GPU, 8 GB' },
        settings: [
          {
            key: 'console',
            launcher_option: 'console',
            current: 'series-x',
            proposed: 'series-s',
            change: true,
            reason: '',
          },
          {
            key: 'upscaler_mode',
            launcher_option: null,
            current: 'default',
            proposed: 'balanced',
            change: true,
            reason: '',
          },
        ],
      }),
    )
    await start({ commands: { recommend } as never })
    await tick()
    await tick()
    expect(screen.queryByTestId('recommend-card')).not.toBeInTheDocument()
    expect(screen.queryByText('Recommended settings for this PC')).not.toBeInTheDocument()
    expect(recommend).not.toHaveBeenCalled()
  })
})

// The card itself, kept for when the game's recommendation is shown again (gameRecommendation.ts).
describe('the recommended settings card', () => {
  beforeEach(() => {
    gameRecommendation.shown = true
  })
  afterEach(() => {
    gameRecommendation.shown = false
  })

  const report: RecommendReport = {
    new_install: true,
    answer: null,
    changes: 2,
    hardware: { summary: 'Sample GPU, 12 GB' },
    settings: [
      {
        key: 'frame_rate',
        launcher_option: null,
        current: 'default',
        proposed: '60',
        change: true,
        reason: 'Matches your screen.',
      },
      {
        key: 'upscaler',
        launcher_option: null,
        current: 'off',
        proposed: 'dlss',
        change: true,
        reason: 'Your card has DLSS.',
      },
      { key: 'reflex', launcher_option: null, current: 'on', proposed: 'on', change: false, reason: 'Already set.' },
    ],
  }
  const withReport = (answer: (action: string) => Promise<RecommendReport | null>) => ({
    recommend: (_config: unknown, action: string) =>
      action === 'read' ? Promise.resolve(structuredClone(report)) : answer(action),
  })

  test('hidden when there is no report', async () => {
    await start()
    expect(screen.queryByTestId('recommend-card')).not.toBeInTheDocument()
  })

  test('shown with the changed lines, by label and not by key', async () => {
    await start({ commands: withReport(() => Promise.resolve(null)) as never })
    const card = await screen.findByTestId('recommend-card')
    expect(card).toHaveTextContent('Recommended settings for this PC')
    expect(card).toHaveTextContent('Sample GPU, 12 GB')
    expect(card).toHaveTextContent('Frame-rate cap')
    expect(card).toHaveTextContent('Upscaler')
    expect(card).not.toHaveTextContent('frame_rate')
    expect(card).not.toHaveTextContent('Reflex')
  })

  test('a key the locale files do not know is named by the backend’s English label, not by its key', async () => {
    const unknown: RecommendReport = {
      ...report,
      changes: 1,
      settings: [
        { key: 'brand_new_key', launcher_option: null, current: 'off', proposed: 'on', change: true, reason: '' },
      ],
    }
    await start({
      commands: { recommend: () => Promise.resolve(structuredClone(unknown)) } as never,
      bootstrap: (boot) => ({
        ...boot,
        definitions: [
          ...boot.definitions,
          {
            key: 'brand_new_key',
            label: 'Brand new thing',
            description: 'What a newer game reads.',
            choices: ['off', 'on'],
            defaultDetail: null,
            advanced: false,
            launchOnly: false,
          },
        ],
      }),
    })
    const card = await screen.findByTestId('recommend-card')
    expect(within(card).getByText('Brand new thing')).toHaveAttribute('title', 'brand_new_key')
  })

  test('a launcher option is named by its label, as on the settings pages; the raw key is its tooltip', async () => {
    const options: RecommendReport = {
      ...report,
      changes: 3,
      settings: [
        {
          key: 'console',
          launcher_option: 'console',
          current: 'series-x',
          proposed: 'series-s',
          change: true,
          reason: '',
        },
        {
          key: 'stream_budget',
          launcher_option: 'stream_budget',
          current: 'auto',
          proposed: '4096',
          change: true,
          reason: '',
        },
        {
          key: 'card_budget',
          launcher_option: 'card_budget',
          current: 'auto',
          proposed: '8192',
          change: true,
          reason: '',
        },
        { key: 'frame_rate', launcher_option: null, current: 'default', proposed: '60', change: true, reason: '' },
      ],
    }
    await start({ commands: { recommend: () => Promise.resolve(structuredClone(options)) } as never })
    const card = await screen.findByTestId('recommend-card')
    const named: [label: string, key: string][] = [
      ['Graphics preset', 'console'],
      ['Stream budget', 'stream_budget'],
      ['Video memory budget', 'card_budget'],
      ['Frame-rate cap', 'frame_rate'],
    ]
    for (const [label, key] of named) {
      expect(within(card).getByText(label)).toHaveAttribute('title', key)
    }
    expect(card).not.toHaveTextContent('stream_budget')
    expect(card).not.toHaveTextContent('card_budget')
  })

  test('already answered: hidden', async () => {
    await start({
      commands: { recommend: () => Promise.resolve({ ...report, answer: 'apply' }) } as never,
    })
    await waitFor(() => expect(stores.recommend.report).not.toBeNull())
    expect(screen.queryByTestId('recommend-card')).not.toBeInTheDocument()
  })

  test('the card sits under the crash notice when both show', async () => {
    const t = await start({ commands: withReport(() => Promise.resolve(null)) as never })
    await screen.findByTestId('recommend-card')
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    const alert = screen.getByRole('alert')
    const card = screen.getByTestId('recommend-card')
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  test('Apply calls the backend, then says so; the card goes', async () => {
    const t = await start({ commands: withReport(() => Promise.resolve(null)) as never })
    await screen.findByTestId('recommend-card')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Apply' }))
    await waitFor(() => expect(stores.recommend.report).toBeNull())
    expect(t.calls.recommend?.some((args) => args[1] === 'apply')).toBe(true)
    expect(stores.notices.items.map((n) => n.title)).toContain('Recommended settings applied.')
    expect(screen.queryByTestId('recommend-card')).not.toBeInTheDocument()
  })

  test('"Not now" declines and says so', async () => {
    const t = await start({ commands: withReport(() => Promise.resolve(null)) as never })
    await screen.findByTestId('recommend-card')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Not now' }))
    await waitFor(() => expect(stores.recommend.report).toBeNull())
    expect(t.calls.recommend?.some((args) => args[1] === 'decline')).toBe(true)
    expect(stores.notices.items.map((n) => n.title)).toContain('Kept your settings.')
  })

  test.each([
    // What process.rs says for an answer stopped at the limit, and for one leonida.exe refused (its last stderr line).
    ['leonida.exe recommend --apply did not answer within 20 s', 'leonida.exe did not answer within 20 s.'],
    [
      'leonida.exe recommend --apply failed: error: settings.ini is read-only (sample)',
      'leonida.exe said: error: settings.ini is read-only (sample)',
    ],
  ])(
    'a failed Apply is an error notice that says in words what the backend said (%s); the card is read again',
    async (message, said) => {
      const t = await start({ commands: withReport(() => Promise.reject(message)) as never })
      await screen.findByTestId('recommend-card')
      const reads = () => t.calls.recommend?.filter((args) => args[1] === 'read').length ?? 0
      const before = reads()
      await userEvent.setup().click(screen.getByRole('button', { name: 'Apply' }))
      await waitFor(() => expect(stores.notices.items).toHaveLength(1))
      expect(stores.notices.items[0]).toMatchObject({
        tone: 'error',
        title: 'Recommended settings not applied',
        body: said,
      })
      expect(reads()).toBe(before + 1)
      // The read still offers it: the card stays for another try, and says the reason only once (in the notice).
      expect(screen.getByTestId('recommend-card')).not.toHaveTextContent(message)
      expect(screen.getByRole('button', { name: 'Apply' })).toBeEnabled()
    },
  )

  test('a failed "Not now" is an error notice too, and says nothing of success', async () => {
    const message = 'leonida.exe recommend --decline failed (exit code 2)'
    await start({ commands: withReport(() => Promise.reject(message)) as never })
    await screen.findByTestId('recommend-card')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Not now' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({
      tone: 'error',
      title: 'Your answer was not saved',
      body: 'leonida.exe stopped with exit code 2.',
    })
  })

  test.each([
    [
      'starting',
      async (t: Awaited<ReturnType<typeof start>>) => t.emit.status(processStatus({ message: 'Starting Play' })),
    ],
    ['preparing', async (t: Awaited<ReturnType<typeof start>>) => t.emit.status(compiling('shaders', 1, 10))],
    ['playing', async (t: Awaited<ReturnType<typeof start>>) => toPlaying(t)],
  ])('Apply and "Not now" are disabled while the run is %s, and come back when it ends', async (_name, drive) => {
    const t = await start({ commands: withReport(() => Promise.resolve(null)) as never })
    await screen.findByTestId('recommend-card')
    const buttons = () => [
      screen.getByRole('button', { name: 'Apply' }),
      screen.getByRole('button', { name: 'Not now' }),
    ]
    for (const button of buttons()) expect(button).toBeEnabled()
    await drive(t)
    flushSync()
    for (const button of buttons()) expect(button).toBeDisabled()
    t.emit.status(processStatus({ active: false, message: '' }))
    flushSync()
    expect(stores.run.state.kind).toBe('ready')
    await screen.findByTestId('recommend-card')
    for (const button of buttons()) expect(button).toBeEnabled()
  })

  test('PLAY is disabled while an answer runs and starts nothing; it comes back when the answer ends', async () => {
    let finish: (r: RecommendReport | null) => void = () => undefined
    const t = await start({
      commands: withReport(() => new Promise<RecommendReport | null>((resolve) => (finish = resolve))) as never,
    })
    await screen.findByTestId('recommend-card')
    const user = userEvent.setup()
    expect(playButton()).toBeEnabled()
    await user.click(screen.getByRole('button', { name: 'Apply' }))
    await waitFor(() => expect(playButton()).toBeDisabled())
    await user.click(playButton())
    expect(t.calls.startProcess).toBeUndefined()
    finish(null)
    await waitFor(() => expect(playButton()).toBeEnabled())
    await user.click(playButton())
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
  })

  test('Compile only is disabled while an answer runs and starts nothing; it comes back when the answer ends', async () => {
    let finish: (r: RecommendReport | null) => void = () => undefined
    const t = await start({
      scenario: 'first-start',
      commands: withReport(() => new Promise<RecommendReport | null>((resolve) => (finish = resolve))) as never,
    })
    await screen.findByTestId('recommend-card')
    const user = userEvent.setup()
    const compileOnly = within(screen.getByTestId('status-line')).getByRole('button', { name: 'Compile only' })
    expect(compileOnly).toBeEnabled()
    await user.click(screen.getByRole('button', { name: 'Apply' }))
    await waitFor(() => expect(compileOnly).toBeDisabled())
    await user.click(compileOnly)
    expect(t.calls.startProcess).toBeUndefined()
    finish(null)
    await waitFor(() => expect(compileOnly).toBeEnabled())
    await user.click(compileOnly)
    await waitFor(() => expect(t.calls.startProcess).toHaveLength(1))
    expect(t.calls.startProcess?.[0]?.[1]).toBe('shaders')
  })

  test('Apply is disabled while the run is stopping', async () => {
    const t = await start({
      commands: { ...withReport(() => Promise.resolve(null)), stopProcess: () => new Promise<void>(() => {}) } as never,
    })
    await screen.findByTestId('recommend-card')
    await toPlaying(t)
    await userEvent.setup().click(playButton())
    expect(stores.run.state.kind).toBe('stopping')
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled()
  })
})

describe('the quick settings drawer', () => {
  const open = async () => {
    await userEvent.setup().click(within(under()).getByRole('button', { name: 'Change' }))
    return screen.getByRole('dialog', { name: 'Quick settings' })
  }

  const group = (drawer: HTMLElement, name: string) => within(drawer).getByRole('radiogroup', { name })

  test('"Change" opens it with the rows of the QUICK list, in order', async () => {
    await start()
    const drawer = await open()
    expect(drawer).toHaveAttribute('aria-hidden', 'false')
    expect(drawer).toHaveTextContent('Applies at next start')
    const labels = [...drawer.querySelectorAll('.row .l b')].map((el) => el.textContent)
    expect(labels).toEqual([
      'Graphics preset',
      'Resolution',
      'Upscaler',
      'Mode',
      'Frame generation',
      'Generator',
      'Frame-rate cap',
    ])
  })

  test('on a MacBook the sizes of its own screen are there at once, before the others, without a look at SETTINGS', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    const own = { id: '\\\\.\\DISPLAY1', number: 1, name: '', width: 3456, height: 2234, primary: true, builtin: true }
    await start({
      commands: { ...gpu('Apple M4 Max'), gameDisplays: () => Promise.resolve([own]) },
      bootstrap: (boot) => ({
        ...boot,
        definitions: [
          { ...boot.definitions[0]!, key: 'resolution', choices: ['3840x2160', '2560x1440', '2304x1440', '1728x1080'] },
        ],
      }),
    })
    const drawer = await open()
    await waitFor(() => expect(stores.displays.current).not.toBeNull())
    await userEvent.setup().click(within(drawer).getByRole('combobox', { name: 'Resolution' }))
    const lines = [...(await screen.findByRole('listbox')).querySelectorAll('li')].map((li) => li.textContent?.trim())
    expect(lines).toEqual([
      'Auto (desktop)',
      'Your Mac’s screen, no black bars',
      '2304 × 1440 Recommended',
      '1728 × 1080',
      'Other sizes, with black bars',
      '3840 × 2160',
      '2560 × 1440',
      // (The one this launcher has, which was not among those it was told of.)
      '1920 × 1080',
    ])
  })

  test('a segmented row writes the launch option; a setting row writes the title setting', async () => {
    await start()
    const drawer = await open()
    await userEvent.setup().click(within(group(drawer, 'Graphics preset')).getByRole('radio', { name: 'Series S' }))
    expect(stores.settings.config.launch.console).toBe('series-s')
    await userEvent.setup().click(within(group(drawer, 'Upscaler')).getByRole('radio', { name: 'DLSS' }))
    expect(stores.settings.values.upscaler).toBe('dlss')
  })

  test('the summary under the button follows what the rows set', async () => {
    await start()
    const drawer = await open()
    await userEvent.setup().click(within(group(drawer, 'Graphics preset')).getByRole('radio', { name: 'Series S' }))
    expect(under()).toHaveTextContent(/^Series S ·/)
  })

  test('Mode and Generator are dimmed, with their reason, while their parent is off', async () => {
    await start()
    const drawer = await open()
    const mode = within(drawer).getByText('Mode').closest('.row') as HTMLElement
    const generator = within(drawer).getByText('Generator').closest('.row') as HTMLElement
    expect(generator).toHaveClass('dim')
    expect(generator).toHaveTextContent('Turn on frame generation to choose')
    expect(mode).not.toHaveClass('dim')
    await userEvent.setup().click(within(group(drawer, 'Upscaler')).getByRole('radio', { name: 'Off' }))
    expect(mode).toHaveClass('dim')
    expect(mode).toHaveTextContent('Only when an upscaler is on')
  })

  test('"All settings" closes it and goes to the settings page', async () => {
    await start()
    const drawer = await open()
    await userEvent.setup().click(within(drawer).getByRole('button', { name: 'All settings' }))
    expect(screen.getByRole('tab', { name: 'Settings' })).toHaveAttribute('aria-selected', 'true')
  })

  test('"All settings" reaches the settings panel through navigate, not by clicking the top bar tab', async () => {
    await start()
    const drawer = await open()
    const tabClicks = vi.spyOn(HTMLButtonElement.prototype, 'click')
    await userEvent.setup().click(within(drawer).getByRole('button', { name: 'All settings' }))
    await waitFor(() => expect(screen.getByRole('tabpanel')).toHaveAttribute('data-for', 'settings'))
    expect(tabClicks).not.toHaveBeenCalled()
  })

  test('opening and closing it plays no entrance again, not even after an idle or blurred spell', async () => {
    const calls: string[] = []
    const animate = vi.fn(function (this: Element, _keys: unknown, options: { duration: number }) {
      calls.push(`${this.className}|${options.duration}`)
      return { finished: Promise.resolve(), cancel: vi.fn() }
    })
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    let clock = Date.now()
    const timers: (() => void)[] = []
    const handlers: Record<string, (() => void)[]> = {}
    const focusHandlers: ((focused: boolean) => void)[] = []
    const motionEnv: MotionEnv = {
      ...env(false),
      now: () => clock,
      setTimer: (fn) => {
        timers.push(fn)
        return () => {}
      },
      listen: (_target, type, handler) => {
        ;(handlers[type] ??= []).push(handler)
        return () => {}
      },
      onFocusChanged: (handler) => {
        focusHandlers.push(handler)
        return Promise.resolve(() => {})
      },
    }
    const t = testBackend()
    render(App, { backend: t.backend, motionEnv, onready: (s: Stores) => (stores = s) })
    await screen.findByRole('tablist')
    await fireEvent.pointerDown(screen.getByTestId('intro'))
    await waitFor(() => expect(stores.hardware.current).not.toBeNull())
    // The page is in: its own entrance has played. From here on nothing may replay.
    calls.length = 0
    // Idle for two minutes, then blurred for over thirty seconds, then the player is back: the budget flips off and on.
    clock += 130_000
    for (const fire of timers.splice(0)) fire()
    expect(stores.motion.animate).toBe(false)
    for (const handler of focusHandlers) handler(false)
    clock += 40_000
    for (const fire of timers.splice(0)) fire()
    for (const handler of focusHandlers) handler(true)
    for (const handler of handlers.pointerdown ?? []) handler()
    expect(stores.motion.animate).toBe(true)
    const user = userEvent.setup()
    await user.click(within(under()).getByRole('button', { name: 'Change' }))
    const drawer = screen.getByRole('dialog', { name: 'Quick settings' })
    await user.click(within(drawer).getByRole('button', { name: 'Close' }))
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(calls).toEqual([])
  })

  test('the link while playing opens it too', async () => {
    const t = await start()
    await toPlaying(t)
    await userEvent.setup().click(within(under()).getByRole('button', { name: 'Settings for next start' }))
    expect(screen.getByRole('dialog', { name: 'Quick settings' })).toHaveAttribute('aria-hidden', 'false')
  })

  test('the MFG card is absent for an RTX 4070 and present for an RTX 3090, with its switch on useMfgUnlocker', async () => {
    await start({ commands: gpu('NVIDIA GeForce RTX 4070') })
    expect(screen.queryByTestId('mfg-card')).not.toBeInTheDocument()
  })

  test('the MFG card for an RTX 3090', async () => {
    await start({ commands: gpu('NVIDIA GeForce RTX 3090') })
    const card = screen.getByTestId('mfg-card')
    expect(card).toHaveTextContent('DLSS frame generation on RTX 30')
    expect(card).toHaveTextContent('Runs through MFG Unlocker')
    // Once per PC the option is turned on for an RTX 20 or 30.
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(true)
    const drawer = await open()
    await userEvent.setup().click(within(drawer).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
  })

  test('turning the MFG switch on selects DLSS frame generation; turning it off turns it off', async () => {
    await start({ commands: gpu('NVIDIA GeForce RTX 3090') })
    stores.settings.setLaunch('useMfgUnlocker', false)
    stores.settings.setValue('frame_generation', '3x')
    stores.settings.setValue('frame_generator', 'fsr')
    const drawer = await open()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    const user = userEvent.setup()
    await user.click(within(drawer).getByRole('switch'))
    expect(setLaunch.mock.calls).toEqual([['useMfgUnlocker', true]])
    expect(setValue.mock.calls).toEqual([['frame_generator', 'dlss']])
    expect(stores.settings.values).toMatchObject({ frame_generation: '3x', frame_generator: 'dlss' })
    setValue.mockClear()
    await user.click(within(drawer).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue.mock.calls).toEqual([['frame_generation', 'off']])
    expect(stores.settings.values).toMatchObject({ frame_generation: 'off', frame_generator: 'dlss' })
  })

  test('turning the MFG switch off leaves FSR frame generation alone', async () => {
    await start({ commands: gpu('NVIDIA GeForce RTX 3090') })
    stores.settings.setLaunch('useMfgUnlocker', true)
    stores.settings.setValue('frame_generation', '3x')
    stores.settings.setValue('frame_generator', 'fsr')
    const drawer = await open()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(within(drawer).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue).not.toHaveBeenCalled()
    expect(stores.settings.values).toMatchObject({ frame_generation: '3x', frame_generator: 'fsr' })
  })

  test('the MFG switch is usable with frame generation off', async () => {
    await start({ commands: gpu('NVIDIA GeForce RTX 3090') })
    stores.settings.setLaunch('useMfgUnlocker', false)
    stores.settings.setValue('frame_generation', 'off')
    const drawer = await open()
    await userEvent.setup().click(within(drawer).getByRole('switch'))
    expect(stores.settings.values).toMatchObject({ frame_generation: '2x', frame_generator: 'dlss' })
  })

  test('the fg-tools line is absent when the tools are unknown', async () => {
    await start()
    expect(screen.queryByTestId('fg-tools')).not.toBeInTheDocument()
  })

  test('the fg-tools line names what is found beside the game', async () => {
    await start({
      commands: {
        fgTools: () =>
          Promise.resolve({
            card: 'Sample',
            mfg_unlocker: { path: 'C:/x', version: '1.7.3' },
            optiscaler: null,
            lines: [],
            summary: 'The game uses it for DLSS frame generation.',
          }),
      },
    })
    await waitFor(() => expect(stores.fgTools.tools).not.toBeNull())
    const line = screen.getByTestId('fg-tools')
    expect(line).toHaveTextContent('Found beside the game: MFG Unlocker 1.7.3')
    expect(line).toHaveTextContent('The game uses it for DLSS frame generation.')
  })
})

describe('the first run', () => {
  const picked = async () => {
    await userEvent.setup().click(screen.getByRole('button', { name: 'Choose folder' }))
  }

  test('step 1 asks for the folder, step 2 waits; Continue is disabled', async () => {
    await start({ scenario: 'first-run' })
    const panel = screen.getByTestId('first-run')
    expect(panel).toHaveTextContent('Game folder')
    expect(panel).toHaveTextContent('The folder you copied from your Xbox')
    expect(panel).toHaveTextContent('Checked after the game folder')
    expect(within(panel).getByRole('button', { name: 'Continue' })).toBeDisabled()
  })

  test('"Choose folder" picks a folder and sets gameDir', async () => {
    await start({ scenario: 'first-run' })
    await picked()
    await waitFor(() => expect(stores.settings.config.paths.gameDir).toBe('C:\\Example\\Picked'))
    expect(screen.getByTestId('first-run')).toHaveTextContent('C:\\Example\\Picked')
    expect(screen.getByRole('button', { name: 'Change' })).toBeInTheDocument()
  })

  test('cancelling the picker changes nothing', async () => {
    const t = await start({
      scenario: 'first-run',
      commands: {},
    })
    t.backend.dialogs.pickFolder = () => Promise.resolve(null)
    await picked()
    expect(stores.settings.config.paths.gameDir).toBe('')
  })

  test('Continue stays disabled until both paths are valid, then shows the screen the prepare state gives', async () => {
    // A later welcome (a saved path gone): PC SETUP was opened once already (beforeEach).
    await start({ scenario: 'first-run' })
    await picked()
    await waitFor(() => expect(stores.settings.config.paths.gameDir).not.toBe(''))
    const panel = screen.getByTestId('first-run')
    expect(within(panel).getByRole('button', { name: 'Continue' })).toBeDisabled()
    expect(panel).toHaveTextContent('Not found')
    expect(await stores.settings.setPath('leonidaExe', 'C:\\Example\\Leonida\\leonida.exe')).toBeNull()
    await waitFor(() => expect(within(panel).getByRole('button', { name: 'Continue' })).toBeEnabled())
    expect(panel).toHaveTextContent('Found')
    expect(headline()).toHaveTextContent('Welcome')
    await userEvent.setup().click(within(panel).getByRole('button', { name: 'Continue' }))
    expect(screen.queryByTestId('first-run')).not.toBeInTheDocument()
    // This scenario's prepare state is unknown: "Ready", with the line that the game may still compile.
    expect(headline()).toHaveTextContent(/^Ready$/)
    expect(screen.getByTestId('status-line')).toHaveTextContent('The game may still compile before it opens.')
    expect(playButton()).toBeEnabled()
  })

  test('a saved game folder that is gone at start brings the first run back with the reason, without PLAY', async () => {
    await start({
      commands: {
        checkPath: (key: string) =>
          key === 'gameDir' ? Promise.reject('Select the folder containing the game (sample).') : Promise.resolve(),
      },
    })
    expect(headline()).toHaveTextContent('Welcome')
    expect(playButton()).toBeNull()
    expect(screen.getByTestId('first-run')).toHaveTextContent('Select the folder containing the game (sample).')
    expect(screen.getByRole('button', { name: 'Choose folder' })).toBeInTheDocument()
  })

  test.each([
    ['dataDir', 'Data folder'],
    ['cacheDir', 'Shader cache folder'],
  ])(
    'a %s refused at start: the first run names it, without PLAY, and links to SETTINGS › Game & Paths',
    async (key, label) => {
      await start({
        commands: {
          checkPath: (k: string) => (k === key ? Promise.reject('Cannot write there (sample).') : Promise.resolve()),
        },
      })
      expect(headline()).toHaveTextContent('Welcome')
      expect(playButton()).toBeNull()
      const card = screen.getByTestId('first-run')
      expect(card).toHaveTextContent(`${label}: Cannot write there (sample).`)
      expect(card).toHaveTextContent('Found')
      expect(within(card).getByRole('button', { name: 'Continue' })).toBeDisabled()
      await userEvent.setup().click(within(card).getByRole('button', { name: 'Fix in Settings › Game & Paths' }))
      const nav = await screen.findByRole('navigation', { name: 'Settings sections' })
      expect(within(nav).getByRole('button', { name: 'Game & Paths' })).toHaveAttribute('aria-current', 'page')
    },
  )

  test('a game folder or leonida.exe edit refused in SETTINGS does not mark its first-run step bad: only a saved path’s check does', async () => {
    let dataOk = false
    await start({
      commands: {
        checkPath: (key: string, value: string) => {
          if (key === 'dataDir' && !dataOk) return Promise.reject('Cannot write there (sample).')
          if ((key === 'gameDir' || key === 'leonidaExe') && value.startsWith('C:\\Nowhere')) {
            return Promise.reject('Refused edit (sample).')
          }
          return Promise.resolve()
        },
      },
    })
    const card = screen.getByTestId('first-run')
    expect(card).toHaveTextContent('Found')
    // Typed in SETTINGS › Game & Paths and refused: the saved paths stay, and stay good.
    expect(await stores.settings.setPath('gameDir', 'C:\\Nowhere')).toBe('Refused edit (sample).')
    expect(await stores.settings.setPath('leonidaExe', 'C:\\Nowhere\\leonida.exe')).toBe('Refused edit (sample).')
    flushSync()
    expect(card).not.toHaveTextContent('Refused edit (sample).')
    expect(card).toHaveTextContent('Found')
    expect(within(card).getByRole('button', { name: 'Change' })).toBeInTheDocument()
    // The data folder is fixed: nothing else holds the first run.
    dataOk = true
    expect(await stores.settings.setPath('dataDir', 'C:\\Example\\Data2')).toBeNull()
    await waitFor(() => expect(within(card).getByRole('button', { name: 'Continue' })).toBeEnabled())
  })

  test('the refusal of a folder chosen here goes once a game folder is saved (from SETTINGS too)', async () => {
    await start({
      scenario: 'first-run',
      commands: {
        checkPath: (key: string, value: string) =>
          key === 'gameDir' && value === 'C:\\Example\\Picked'
            ? Promise.reject('Not a game folder (sample).')
            : Promise.resolve(),
      },
    })
    await picked()
    const card = screen.getByTestId('first-run')
    await waitFor(() => expect(card).toHaveTextContent('Not a game folder (sample).'))
    expect(await stores.settings.setPath('gameDir', 'C:\\Example\\Game')).toBeNull()
    flushSync()
    expect(card).not.toHaveTextContent('Not a game folder (sample).')
    expect(card).toHaveTextContent('C:\\Example\\Game')
  })

  test('the game folder and Mandy files steps carry no such line', async () => {
    await start({ scenario: 'first-run' })
    expect(screen.getByTestId('first-run')).not.toHaveTextContent('Fix in Settings')
  })

  test('Continue hands the focus to the PLAY button (the panel and its focused button go away)', async () => {
    await start({ scenario: 'first-run' })
    await picked()
    await waitFor(() => expect(stores.settings.config.paths.gameDir).not.toBe(''))
    expect(await stores.settings.setPath('leonidaExe', 'C:\\Example\\Leonida\\leonida.exe')).toBeNull()
    const go = within(screen.getByTestId('first-run')).getByRole('button', { name: 'Continue' })
    await waitFor(() => expect(go).toBeEnabled())
    await userEvent.setup().click(go)
    await waitFor(() => expect(playButton()).toHaveFocus())
  })

  test('step 2 says the Mandy files are found, without a version: the backend reads none (the launcher’s is not theirs)', async () => {
    await start({ scenario: 'first-run' })
    await picked()
    await waitFor(() => expect(stores.settings.config.paths.gameDir).not.toBe(''))
    expect(await stores.settings.setPath('leonidaExe', 'C:\\Example\\Leonida\\leonida.exe')).toBeNull()
    const step = await screen.findByText(/^Found/)
    expect(step).toHaveTextContent(/^Found$/)
    expect(screen.getByTestId('first-run')).not.toHaveTextContent(stores.version)
  })

  test('a folder the backend refuses shows why and keeps Continue disabled', async () => {
    await start({ scenario: 'first-run', commands: { checkPath: () => Promise.reject('Not a game folder (sample).') } })
    await picked()
    await waitFor(() => expect(screen.getByTestId('first-run')).toHaveTextContent('Not a game folder (sample).'))
    expect(screen.getByRole('button', { name: 'Continue' })).toBeDisabled()
  })
})

describe('one notice column', () => {
  test('a page card and a store notice share the host’s column, the card first', async () => {
    const t = await start()
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    stores.notices.push({ tone: 'info', title: 'Logs saved (sample)' })
    flushSync()
    const column = screen.getByTestId('notice-host')
    const card = screen.getByRole('alert')
    const stored = screen.getByText('Logs saved (sample)')
    expect(column).toContainElement(card)
    expect(column).toContainElement(stored)
    expect(card.closest('[data-notice-slot]')).not.toBeNull()
    expect(stored.closest('[data-notice-slot]')).toBeNull()
    expect(card.compareDocumentPosition(stored) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  test('the recommended-settings card is in the slot too', async () => {
    gameRecommendation.shown = true
    onTestFinished(() => {
      gameRecommendation.shown = false
    })
    await start({
      commands: {
        recommend: () =>
          Promise.resolve({
            new_install: true,
            answer: null,
            changes: 1,
            hardware: { summary: 'Sample' },
            settings: [
              {
                key: 'frame_rate',
                launcher_option: null,
                current: 'default',
                proposed: '60',
                change: true,
                reason: 'r',
              },
            ],
          }),
      },
    })
    const card = await screen.findByTestId('recommend-card')
    expect(card.closest('[data-notice-slot]')).not.toBeNull()
    expect(screen.getByTestId('notice-host')).toContainElement(card)
  })

  test('another page leaves the slot empty', async () => {
    const t = await start()
    await toPlaying(t)
    t.emit.status(failed())
    flushSync()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Log' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(document.querySelector('[data-notice-slot]')?.childElementCount).toBe(0)
  })
})

describe('"(Not)" leaves before the game plays', () => {
  const stub = () => {
    const gates: (() => void)[] = []
    const cancels: ReturnType<typeof vi.fn>[] = []
    const animate = vi.fn((_keys: unknown, options: { duration: number }) => {
      const cancel = vi.fn()
      cancels.push(cancel)
      return {
        finished: options.duration === 820 ? new Promise<void>((resolve) => gates.push(resolve)) : Promise.resolve(),
        cancel,
      }
    })
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    return { animate, gates, cancels }
  }
  const collapses = (animate: ReturnType<typeof stub>['animate']) =>
    animate.mock.calls.filter((args) => args[1].duration === 820)

  async function compileThenPlay(t: Awaited<ReturnType<typeof start>>) {
    t.emit.status(compiling('shaders', 100, 1000))
    flushSync()
    expect(headline()).toHaveTextContent('(Not) ready')
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
  }

  test('with motion the word collapses for 820 ms, the headline holds, then "Playing" takes over', async () => {
    const { animate, gates } = stub()
    const t = await start({ scenario: 'first-start', reduced: false })
    await fireEvent.pointerDown(screen.getByTestId('intro'))
    await compileThenPlay(t)
    expect(collapses(animate)).toHaveLength(1)
    expect(headline()).toHaveTextContent('(Not) ready')
    expect(headline().querySelector('.w.not')).not.toBeNull()
    for (const open of gates) open()
    await waitFor(() => expect(headline()).toHaveTextContent('Playing'))
    expect(headline().querySelector('.w.not')).toBeNull()
  })

  test('the same on the way to the starting screen', async () => {
    const { animate, gates } = stub()
    // A run that starts once the pipelines are prepared shows Launching (one that will compile first stays on the
    // compile screen: see "first start, PLAY pressed"). The prepare state is refreshed at each run's end.
    let prepared: PrepareState = 'not_prepared'
    const t = await start({
      scenario: 'first-start',
      reduced: false,
      commands: { prepareStatus: () => Promise.resolve({ state: prepared }) },
    })
    await fireEvent.pointerDown(screen.getByTestId('intro'))
    t.emit.status(compiling('shaders', 100, 1000))
    flushSync()
    prepared = 'prepared'
    await stores.prepare.refresh()
    t.emit.status(processStatus({ active: false, message: '' }))
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(stores.run.state.kind).toBe('starting')
    expect(collapses(animate)).toHaveLength(1)
    for (const open of gates) open()
    await waitFor(() => expect(headline()).toHaveTextContent('Launching'))
  })

  test('without motion "Playing" comes at once', async () => {
    const t = await start({ scenario: 'first-start', reduced: true })
    await compileThenPlay(t)
    expect(headline()).toHaveTextContent('Playing')
    expect(headline().querySelector('.w.not')).toBeNull()
  })
})

describe('the recommended settings line', () => {
  const hint = () => screen.getByTestId('recommended-hint')
  const nvidia8 = (): Partial<TestBackendOptions['commands']> => ({
    hardwareInfo: () =>
      Promise.resolve<Hardware>({
        gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
        vramBytes: 8 * 2 ** 30,
        logicalCores: 8,
        os: 'Windows',
        driver: '1',
      }),
  })

  test('under the summary: a link that applies the whole advice, then "Recommended settings ✓"', async () => {
    await start({ commands: nvidia8() as never })
    expect(under()).toHaveTextContent(/^Series X · 1080p/)
    const link = within(hint()).getByRole('button', { name: 'Apply the recommended settings' })
    await userEvent.setup().click(link)
    expect(await within(hint()).findByText('Recommended settings ✓')).toBeInTheDocument()
    expect(stores.settings.config.launch.console).toBe('series-s')
    // The profile of an 8 GB card (recommend.rs); frame generation only from 10 GB, and Reflex is on by itself.
    expect(stores.settings.values).toEqual({ upscaler: 'dlss', upscaler_mode: 'quality' })
    expect(stores.settings.config.launch.useMfgUnlocker).not.toBe(true)
    expect(under()).toHaveTextContent(/^Series S · 1080p · DLSS Quality/)
    // What was there is not lost: "Custom" on SETTINGS puts it back.
    expect(stores.settings.config.ownSettings).toMatchObject({ console: 'series-x', upscaler_mode: 'quality' })
  })

  test('already as advised: only the discreet ✓ line, no link', async () => {
    await start({
      commands: {
        ...nvidia8(),
        loadSettings: async () => ({
          upscaler: 'dlss',
          upscaler_mode: 'quality',
        }),
      } as never,
    })
    stores.settings.setLaunch('console', 'series-s')
    expect(await within(hint()).findByText('Recommended settings ✓')).toBeInTheDocument()
    expect(within(hint()).queryByRole('button')).not.toBeInTheDocument()
  })

  test('not while the game plays', async () => {
    const t = await start({ commands: nvidia8() as never })
    expect(hint()).toBeInTheDocument()
    await toPlaying(t)
    expect(screen.queryByTestId('recommended-hint')).not.toBeInTheDocument()
  })
})

describe('the session time', () => {
  const fake = () => vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
  /**
   * Counts the 1 s intervals made from now on and still running (the session clock's; testing-library's own polling
   * interval is not one of them). Call it after `fake()`.
   */
  const trackTicks = () => {
    const set = vi.spyOn(globalThis, 'setInterval')
    const clear = vi.spyOn(globalThis, 'clearInterval')
    return (): number => {
      const cleared = new Set(clear.mock.calls.map((call) => call[0]))
      return set.mock.calls.filter((call, i) => call[1] === 1000 && !cleared.has(set.mock.results[i]?.value)).length
    }
  }

  test('it advances once a second while the window is visible', async () => {
    fake()
    const t = await start()
    await toPlaying(t)
    expect(under()).toHaveTextContent('Session 0:00')
    await vi.advanceTimersByTimeAsync(5000)
    expect(under()).toHaveTextContent('Session 0:05')
    await vi.advanceTimersByTimeAsync(65_000)
    expect(under()).toHaveTextContent('Session 1:10')
  })

  /**
   * The app with the real motion env over the test window (reduced motion: no intro), so the clock follows the window's
   * own state; the page's `hasFocus()` is stuck at true, as WebView2's is behind another app.
   */
  async function startOnWindow() {
    vi.spyOn(document, 'hasFocus').mockReturnValue(true)
    const t = testBackend()
    const motionEnv: MotionEnv = {
      ...createMotionEnv(t.backend.window, () => t.backend.commands.windowIsForeground()),
      reducedMotion: () => ({ matches: true, onChange: () => () => {} }),
    }
    render(App, { backend: t.backend, motionEnv, onready: (s: Stores) => (stores = s) })
    await screen.findByRole('tablist')
    await waitFor(() => expect(stores.hardware.current).not.toBeNull())
    return t
  }

  /** The chip's visible words (its live region for screen readers says "Playing" apart, its width holder is hidden). */
  const chip = () => screen.getByTestId('chip-text')
  /** Any m:ss on the line or in the chip: a time shown. */
  const TIME = /\d+:\d\d/
  /** The window's answer arrives, the readers run again, and the clock's reader count drops (a microtask later). */
  const settle = async () => {
    await vi.advanceTimersByTimeAsync(0)
    await vi.advanceTimersByTimeAsync(0)
  }

  test('hidden: the line and the chip show no time, no 1 s timer; visible again, the right time at once', async () => {
    fake()
    const ticking = trackTicks()
    const t = await startOnWindow()
    await toPlaying(t)
    await vi.advanceTimersByTimeAsync(3000)
    expect(under()).toHaveTextContent('Session 0:03')
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
    document.dispatchEvent(new Event('visibilitychange'))
    await settle()
    expect(ticking()).toBe(0)
    await vi.advanceTimersByTimeAsync(10_000)
    expect(under()).not.toHaveTextContent(TIME)
    expect(chip()).toHaveTextContent(/^Playing$/)
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
    document.dispatchEvent(new Event('visibilitychange'))
    await vi.advanceTimersByTimeAsync(0)
    expect(under()).toHaveTextContent('Session 0:13')
    expect(chip()).toHaveTextContent('Playing · 0:13')
    await vi.advanceTimersByTimeAsync(2000)
    expect(under()).toHaveTextContent('Session 0:15')
  })

  test('another app in front (the window unfocused): no time on the line or the chip, no 1 s timer; focused again, the right time at once', async () => {
    fake()
    const ticking = trackTicks()
    const t = await startOnWindow()
    await toPlaying(t)
    await vi.advanceTimersByTimeAsync(3000)
    expect(chip()).toHaveTextContent('Playing · 0:03')
    expect(ticking()).toBe(1)
    t.setFocused(false)
    await settle()
    expect(under()).not.toHaveTextContent(TIME)
    expect(chip()).toHaveTextContent(/^Playing$/)
    expect(ticking()).toBe(0)
    await vi.advanceTimersByTimeAsync(60_000)
    expect(chip()).toHaveTextContent(/^Playing$/)
    t.setFocused(true)
    await vi.advanceTimersByTimeAsync(0)
    expect(under()).toHaveTextContent('Session 1:03')
    expect(chip()).toHaveTextContent('Playing · 1:03')
    expect(ticking()).toBe(1)
  })

  test('minimised (the page still says visible): no time, no 1 s timer; restored, the right time at once', async () => {
    fake()
    const ticking = trackTicks()
    const t = await startOnWindow()
    await toPlaying(t)
    expect(ticking()).toBe(1)
    t.setMinimized(true)
    await settle()
    expect(under()).not.toHaveTextContent(TIME)
    expect(chip()).toHaveTextContent(/^Playing$/)
    expect(ticking()).toBe(0)
    await vi.advanceTimersByTimeAsync(5000)
    t.setMinimized(false)
    await settle()
    expect(under()).toHaveTextContent('Session 0:05')
    expect(chip()).toHaveTextContent('Playing · 0:05')
    expect(ticking()).toBe(1)
  })

  // The chip sits beside PLAY at the foot of the other pages: a narrower chip would move its dot and words. While
  // the time is gone, a hidden copy of the words with the time shares the words' grid cell and keeps the width.
  test('the chip keeps its width while its time is gone: a hidden copy with the time holds it, unchanged until seen again', async () => {
    // The chip's own CSS in the page (jsdom gets no component CSS otherwise).
    const file = resolve(process.cwd(), 'src', 'app', 'StatusChip.svelte')
    const style = document.head.appendChild(document.createElement('style'))
    style.textContent = compile(readFileSync(file, 'utf8'), { filename: file, css: 'external' }).css?.code ?? ''
    onTestFinished(() => style.remove())
    fake()
    const t = await startOnWindow()
    await toPlaying(t)
    await vi.advanceTimersByTimeAsync(3000)
    expect(screen.queryByTestId('chip-holder')).toBeNull()
    t.setFocused(false)
    await settle()
    const holder = screen.getByTestId('chip-holder')
    expect(holder).toHaveTextContent(/^Playing · 0:03$/)
    expect(getComputedStyle(holder).visibility).toBe('hidden')
    // On PLAY the bar has the dot alone, the headline says the state; at the foot of the other pages the words show.
    expect(getComputedStyle(holder.parentElement as HTMLElement).display).toBe('none')
    screen.getByTestId('status-chip').classList.remove('only')
    expect(getComputedStyle(holder.parentElement as HTMLElement).display).toBe('grid')
    expect(holder.parentElement).toBe(chip().parentElement)
    // One cell for both: auto-placed, the copy would take a second row and make the chip two lines tall.
    expect(getComputedStyle(holder).gridArea).toBe('1 / 1')
    expect(getComputedStyle(chip()).gridArea).toBe('1 / 1')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(screen.getByTestId('chip-holder')).toBe(holder)
    expect(holder).toHaveTextContent(/^Playing · 0:03$/)
    t.setFocused(true)
    await settle()
    expect(screen.queryByTestId('chip-holder')).toBeNull()
    expect(chip()).toHaveTextContent(/^Playing · 1:03$/)
  })

  // The line is a flex row with its parts at both ends (space-between) and a min-height: while its text part stays, even
  // empty, the link keeps its place at the right end and the row its height. Without it the link would jump left.
  test('without its time the line keeps its shape: its text part stays (empty), the same link stays last', async () => {
    fake()
    const t = await startOnWindow()
    await toPlaying(t)
    const parts = () => [...under().children].map((child) => child.tagName)
    const timed = parts()
    const link = within(under()).getByRole('button', { name: 'Settings for next start' })
    expect(under().lastElementChild).toBe(link)
    t.setFocused(false)
    await vi.advanceTimersByTimeAsync(0)
    expect(parts()).toEqual(timed)
    expect(under().lastElementChild).toBe(link)
    expect(under().firstElementChild).toHaveTextContent(/^$/)
  })

  test('one 1 Hz timer while playing, for the chip and the under line together; none when not playing', async () => {
    fake()
    // The page's own 1 s intervals still running (jsdom's animation-frame interval is not one of them).
    const ticking = trackTicks()
    const t = await start()
    expect(ticking()).toBe(0)
    await toPlaying(t)
    flushSync()
    expect(ticking()).toBe(1)
    await vi.advanceTimersByTimeAsync(3000)
    expect(under()).toHaveTextContent('Session 0:03')
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Playing · 0:03')
    t.emit.status(processStatus({ active: false, message: '' }))
    flushSync()
    expect(stores.run.state.kind).toBe('ready')
    expect(ticking()).toBe(0)
  })

  test('the time counts from the moment playing began, whatever page was shown meanwhile', async () => {
    fake()
    const t = await start()
    await toPlaying(t)
    await vi.advanceTimersByTimeAsync(20_000)
    fireEvent.click(screen.getByRole('tab', { name: 'Log' }))
    await vi.advanceTimersByTimeAsync(10_000)
    fireEvent.click(screen.getByRole('tab', { name: 'Play' }))
    await vi.advanceTimersByTimeAsync(0)
    expect(under()).toHaveTextContent('Session 0:30')
  })
})

describe('the headline', () => {
  const animateSpy = () => {
    const animate = vi.fn<
      (keys: unknown, options: { duration: number }) => { finished: Promise<void>; cancel: () => void }
    >(() => ({ finished: Promise.resolve(), cancel: vi.fn() }))
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    return animate
  }

  test('a word that starts with "(" is outlined, and a "(Not)" takes the opacity it is given', () => {
    render(Headline, { text: '(Not) ready', notOpacity: 0.862, animate: false, phase: 'none' })
    const not = screen.getByRole('heading').querySelector('.w.not') as HTMLElement
    expect(not).toHaveTextContent('(Not)')
    expect(not.style.opacity).toBe('0.862')
    expect(screen.getByRole('heading').querySelector('.w:not(.not)')).toHaveTextContent('ready')
  })

  test('without motion the "(Not)" goes at once when the word changes to "Ready"', async () => {
    const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: false, phase: 'none' })
    await rerender({ text: 'Ready', notOpacity: 1, animate: false, phase: 'none' })
    expect(screen.getByRole('heading')).toHaveTextContent('Ready')
    expect(screen.getByRole('heading').querySelector('.w.not')).toBeNull()
  })

  test('with motion the "(Not)" collapses for 820 ms before "Ready" swaps in', async () => {
    const animate = animateSpy()
    let finish: () => void = () => {}
    animate.mockImplementation(() => ({
      finished: new Promise<void>((resolve) => (finish = resolve)),
      cancel: vi.fn(),
    }))
    const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
    animate.mockClear()
    await rerender({ text: 'Ready', notOpacity: 1, animate: true, phase: 'none' })
    const call = animate.mock.calls.find(
      (args) => (args as unknown[])[1] && (args as unknown as [unknown, { duration: number }])[1].duration === 820,
    )
    expect(call).toBeDefined()
    expect(screen.getByRole('heading').querySelector('.w.not')).not.toBeNull()
    finish()
    await waitFor(() => expect(screen.getByRole('heading').querySelector('.w.not')).toBeNull())
    expect(screen.getByRole('heading')).toHaveTextContent('Ready')
  })

  test('"(Not)" collapses first when the headline goes to another word than "Ready", then that word rises', async () => {
    const animate = animateSpy()
    let finish: () => void = () => {}
    animate.mockImplementation((_keys: unknown, options: { duration: number }) => ({
      finished: options.duration === 820 ? new Promise<void>((resolve) => (finish = resolve)) : Promise.resolve(),
      cancel: vi.fn(),
    }))
    const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
    animate.mockClear()
    await rerender({ text: 'Playing', notOpacity: 1, animate: true, phase: 'none' })
    expect(
      animate.mock.calls.filter((args) => (args as unknown as [unknown, { duration: number }])[1].duration === 820),
    ).toHaveLength(1)
    expect(screen.getByRole('heading')).toHaveTextContent('(Not) ready')
    finish()
    await waitFor(() => expect(screen.getByRole('heading')).toHaveTextContent('Playing'))
    expect(screen.getByRole('heading').querySelector('.w.not')).toBeNull()
    const rises = animate.mock.calls.filter(
      (args) => (args as unknown as [unknown, { duration: number }])[1].duration === 860,
    )
    expect(rises.length).toBeGreaterThan(0)
  })

  test('a new change cancels the collapse under way, so "(Not)" is never left collapsed', async () => {
    const animate = animateSpy()
    const cancel = vi.fn()
    let finish: () => void = () => {}
    animate.mockImplementation((_keys: unknown, options: { duration: number }) => ({
      finished: options.duration === 820 ? new Promise<void>((resolve) => (finish = resolve)) : Promise.resolve(),
      cancel,
    }))
    const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
    await rerender({ text: 'Ready', notOpacity: 1, animate: true, phase: 'none' })
    expect(cancel).not.toHaveBeenCalled()
    await rerender({ text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
    expect(cancel).toHaveBeenCalledTimes(1)
    finish()
    await Promise.resolve()
    await Promise.resolve()
    expect(screen.getByRole('heading')).toHaveTextContent('(Not) ready')
    expect(screen.getByRole('heading').querySelector('.w.not')).not.toBeNull()
  })

  test('a cancelled collapse leaves no unhandled rejection (cancel() rejects `finished` with an AbortError)', async () => {
    const animate = animateSpy()
    animate.mockImplementation((_keys: unknown, options: { duration: number }) => {
      if (options.duration !== 820) return { finished: Promise.resolve(), cancel: vi.fn() }
      let reject: (reason: unknown) => void = () => {}
      const finished = new Promise<void>((_, fail) => (reject = fail))
      return { finished, cancel: () => reject(new DOMException('The animation was aborted', 'AbortError')) }
    })
    const unhandled = vi.fn()
    process.on('unhandledRejection', unhandled)
    try {
      const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
      await rerender({ text: 'Ready', notOpacity: 1, animate: true, phase: 'none' })
      await rerender({ text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
      await new Promise((resolve) => setTimeout(resolve, 20))
      expect(unhandled).not.toHaveBeenCalled()
      expect(screen.getByRole('heading')).toHaveTextContent('(Not) ready')
    } finally {
      process.off('unhandledRejection', unhandled)
    }
  })

  test('the words do not rise after the collapse when motion went off meanwhile (the game runs)', async () => {
    const animate = animateSpy()
    let finish: () => void = () => {}
    animate.mockImplementation((_keys: unknown, options: { duration: number }) => ({
      finished: options.duration === 820 ? new Promise<void>((resolve) => (finish = resolve)) : Promise.resolve(),
      cancel: vi.fn(),
    }))
    const { rerender } = render(Headline, { text: '(Not) ready', notOpacity: 1, animate: true, phase: 'none' })
    animate.mockClear()
    // The game starts: the text and the motion setting change together, the collapse still plays.
    await rerender({ text: 'Playing', notOpacity: 1, animate: false, phase: 'none' })
    expect(animate).toHaveBeenCalledTimes(1)
    finish()
    await waitFor(() => expect(screen.getByRole('heading')).toHaveTextContent('Playing'))
    expect(screen.getByRole('heading').querySelector('.w.not')).toBeNull()
    expect(
      animate.mock.calls.filter((args) => (args as unknown as [unknown, { duration: number }])[1].duration === 860),
    ).toHaveLength(0)
    expect(animate).toHaveBeenCalledTimes(1)
  })

  test('with motion a new headline rises word by word (860 ms, 80 ms apart)', async () => {
    const animate = animateSpy()
    const { rerender } = render(Headline, { text: 'Ready', notOpacity: 1, animate: true, phase: 'none' })
    animate.mockClear()
    await rerender({ text: 'Launching', notOpacity: 1, animate: true, phase: 'none' })
    const options = animate.mock.calls.map(
      (args) => (args as unknown as [unknown, { duration: number; delay: number }])[1],
    )
    expect(options).toContainEqual(expect.objectContaining({ duration: 860, delay: 60 }))
  })

  test('without motion nothing is animated', async () => {
    const animate = animateSpy()
    const { rerender } = render(Headline, { text: 'Ready', notOpacity: 1, animate: false, phase: 'none' })
    await rerender({ text: 'Launching', notOpacity: 1, animate: false, phase: 'none' })
    expect(animate).not.toHaveBeenCalled()
  })

  test('while the intro hides the page the words wait, and rise when the interface comes in', async () => {
    const animate = animateSpy()
    const { rerender } = render(Headline, { text: 'Ready', notOpacity: 1, animate: true, phase: 'wait' })
    expect(animate).not.toHaveBeenCalled()
    await rerender({ text: 'Ready', notOpacity: 1, animate: true, phase: 'enter' })
    expect(animate).toHaveBeenCalled()
  })
})

describe('the headline fits its column on one line', () => {
  /*
   * jsdom lays nothing out: here a letter (or space) of the headline is 54 px wide at the full size, scaled by the
   * headline's --fit, so "Willkommen" is 540 px in the 480 px first-run column and "(Nicht) bereit" 756 px in 560 px.
   */
  const LETTER = 54
  const fitOf = (h2: HTMLElement) => Number(h2.style.getPropertyValue('--fit') || '1')
  const letters = (el: Element) => (el.textContent ?? '').replace(/\s+/g, ' ').trim().length

  function column(width: number): HTMLElement {
    vi.spyOn(Element.prototype, 'scrollWidth', 'get').mockImplementation(function (this: Element) {
      const h2 = this.closest('h2')
      return h2 ? Math.ceil(letters(this) * LETTER * fitOf(h2)) : 0
    })
    const target = document.body.appendChild(document.createElement('div'))
    Object.defineProperty(target, 'clientWidth', { configurable: true, get: () => width })
    return target
  }

  /** The headline's width as drawn, against the column: it fits, and it is not shrunk more than it needs. */
  function expectFitted(width: number) {
    const h2 = screen.getByRole('heading')
    const drawn = letters(h2) * LETTER * fitOf(h2)
    expect(drawn).toBeLessThanOrEqual(width)
    expect(drawn).toBeGreaterThan(width * 0.97)
  }

  const props = (text: string) => ({ text, notOpacity: 1, animate: false, phase: 'none' as const })

  test('a word wider than its column is scaled down to the column ("Willkommen" in the first-run column)', async () => {
    render(Headline, { target: column(480), props: props('Willkommen') })
    await waitFor(() => expectFitted(480))
  })

  test('two words are scaled to one line rather than wrapped ("(Nicht) bereit")', async () => {
    render(Headline, { target: column(560), props: props('(Nicht) bereit') })
    await waitFor(() => expectFitted(560))
  })

  test('a headline that fits keeps the full size', async () => {
    render(Headline, { target: column(560), props: props('Bereit') })
    await tick()
    expect(fitOf(screen.getByRole('heading'))).toBe(1)
  })

  test('a new text is measured once its own words are on screen, not the previous ones', async () => {
    const { rerender } = render(Headline, { target: column(560), props: props('Bereit') })
    await rerender(props('(Nicht) bereit'))
    await waitFor(() => expectFitted(560))
    await rerender(props('Bereit'))
    await waitFor(() => expect(fitOf(screen.getByRole('heading'))).toBe(1))
  })

  test('with motion, "(Nicht)" collapsing away leaves "Bereit" at the size it had: no jump at the end of the collapse', async () => {
    const animate = vi.fn(() => ({ finished: Promise.resolve(), cancel: vi.fn() }))
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    const moving = (text: string) => ({ ...props(text), animate: true })
    const { rerender } = render(Headline, { target: column(560), props: moving('(Nicht) bereit') })
    await waitFor(() => expectFitted(560))
    const h2 = screen.getByRole('heading')
    const fitted = fitOf(h2)
    expect(fitted).toBeLessThan(1)
    await rerender(moving('Bereit'))
    await waitFor(() => expect(h2).toHaveTextContent(/^Bereit$/))
    await tick()
    await tick()
    expect(fitOf(h2)).toBe(fitted)
    // The next text is measured again.
    await rerender(moving('Starten'))
    await waitFor(() => expect(fitOf(h2)).toBe(1))
  })
})

describe('the entrance', () => {
  test('the PLAY button block comes in 120 ms after the interface does (650 ms), and only then', async () => {
    const animate = vi.fn(() => ({ finished: Promise.resolve(), cancel: vi.fn() }))
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const t = testBackend()
    render(App, { backend: t.backend, motionEnv: env(false), onready: (s: Stores) => (stores = s) })
    await vi.advanceTimersByTimeAsync(10)
    const frame = screen.getByTestId('app-frame')
    expect(frame).toHaveClass('introing')
    const ctaCalls = () =>
      animate.mock.calls.filter((args) => {
        const options = (args as unknown as [unknown, { duration: number; delay: number }])[1]
        return options.duration === 650 && options.delay === 120
      })
    expect(ctaCalls()).toHaveLength(0)
    await vi.advanceTimersByTimeAsync(1400)
    expect(frame).toHaveClass('uiin')
    expect(ctaCalls().length).toBeGreaterThanOrEqual(1)
  })

  test('under reduced motion there is no intro and nothing enters', async () => {
    const animate = vi.fn(() => ({ finished: Promise.resolve(), cancel: vi.fn() }))
    Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
    await start({ reduced: true })
    expect(animate).not.toHaveBeenCalled()
  })
})

describe('the logo glow', () => {
  test('three layers, each a continuous animation that the motion rules can pause', () => {
    render(Logo)
    const layers = ['g-wave', 'g-soft', 'g-tight'].map((name) => document.querySelector(`.gw.${name}`))
    for (const layer of layers) {
      expect(layer).not.toBeNull()
      expect(layer).toHaveClass('loop')
      expect(layer?.querySelector('i')).not.toBeNull()
    }
  })

  test('the tokens carry the mockup’s gradients, blurs and scales (INVENTORY 1.7)', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/styles/tokens.css'), 'utf8')
    const token = (name: string) => new RegExp(`${name}:\\s*([^;]+);`).exec(css)?.[1]?.replace(/\s+/g, ' ').trim()
    expect(token('--glow-wave-grad')).toBe('linear-gradient(180deg, #6aa0ff, #ff5fa2 52%, #ff9a55)')
    expect(token('--glow-soft-grad')).toBe('linear-gradient(180deg, #4f86ff, #f9488c 52%, #ff8a4a)')
    expect(token('--glow-tight-grad')).toBe('linear-gradient(180deg, #8cc0ff, #ff7ab8 52%, #ffb070)')
    expect(token('--glow-wave-blur')).toBe('blur(14px)')
    expect(token('--glow-soft-blur')).toBe('blur(22px)')
    expect(token('--glow-tight-blur')).toBe('blur(6px)')
    expect(token('--glow-soft-scale')).toBe('1.07')
    expect(token('--glow-tight-scale')).toBe('1.015')
  })

  test('the glow is on the PLAY page', async () => {
    await start()
    expect(document.querySelector('.gw.g-wave')).not.toBeNull()
  })
})
