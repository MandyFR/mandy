import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { flushSync } from 'svelte'
import { compile } from 'svelte/compiler'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../lib/i18n/index.svelte'
import { processStatus, testBackend, type TestBackendOptions } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'
import { UI_IN_MS } from './intro'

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

let paused = true
let stores: Stores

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
  delete (document as { startViewTransition?: unknown }).startViewTransition
  Reflect.deleteProperty(HTMLMediaElement.prototype, 'paused')
})

interface Options extends TestBackendOptions {
  reduced?: boolean
}

/** The app on a test backend, rendered and past its start (the tab list is there). */
async function start(options: Options = {}) {
  const t = testBackend(options)
  render(App, {
    backend: t.backend,
    motionEnv: env(options.reduced ?? false),
    onready: (s: Stores) => {
      stores = s
    },
  })
  await screen.findByRole('tablist')
  return t
}

/** Reduced motion by default: no intro, no animation; the tests of the shell proper start here. */
function startPlain(options: Options = {}) {
  return start({ ...options, reduced: options.reduced ?? true })
}

describe('start', () => {
  test('the app mounts its frame', () => {
    render(App)
    expect(screen.getByTestId('app-frame')).toBeInTheDocument()
  })

  test('the first frame does not wait for the PC checks, the stats, the tools, the hardware or the update check', async () => {
    const never = () => new Promise<never>(() => {})
    await startPlain({
      commands: {
        pcChecks: never,
        launcherStats: never,
        fgTools: never,
        recommend: never,
        hardwareInfo: never,
        checkUpdate: never,
      },
    })
    expect(screen.getByRole('tablist')).toBeInTheDocument()
    expect(stores.setup.loading).toBe(true)
  })

  test('without a backend the frame says it could not start', async () => {
    render(App)
    expect(await screen.findByRole('alert')).toHaveTextContent(/No Tauri backend/)
  })
})

describe('tabs', () => {
  test('a tab list with the six pages in order; Play is selected', async () => {
    await startPlain()
    const tabs = screen.getAllByRole('tab')
    expect(tabs).toHaveLength(6)
    expect(tabs[0]).toHaveAccessibleName('Play')
    expect(tabs[1]).toHaveAccessibleName('Benchmark')
    expect(tabs[2]).toHaveAccessibleName(/^PC Setup/)
    expect(tabs[3]).toHaveAccessibleName('Settings')
    expect(tabs[4]).toHaveAccessibleName('Mods')
    expect(tabs[5]).toHaveAccessibleName('Log')
    expect(tabs[0]).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Play')
  })

  test('clicking Log shows the log’s tab panel', async () => {
    await startPlain()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Log' }))
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Log')
    expect(screen.getByRole('tab', { name: 'Log' })).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByRole('tab', { name: 'Play' })).toHaveAttribute('aria-selected', 'false')
  })

  test('the arrow keys move between tabs', async () => {
    await startPlain()
    const user = userEvent.setup()
    screen.getByRole('tab', { name: 'Play' }).focus()
    await user.keyboard('{ArrowRight}')
    expect(screen.getByRole('tab', { name: 'Benchmark' })).toHaveAttribute('aria-selected', 'true')
    await user.keyboard('{ArrowLeft}{ArrowLeft}')
    expect(screen.getByRole('tab', { name: 'Log' })).toHaveAttribute('aria-selected', 'true')
  })

  test('a tab points only at a panel that is there: the selected tab at the one panel shown', async () => {
    await startPlain()
    const user = userEvent.setup()
    for (const name of ['Play', /PC Setup/, 'Settings', 'Log']) {
      await user.click(screen.getByRole('tab', { name }))
      for (const tab of screen.getAllByRole('tab')) {
        const controls = tab.getAttribute('aria-controls')
        if (controls !== null)
          expect(document.getElementById(controls), `${tab.id} controls ${controls}`).not.toBeNull()
      }
      expect(screen.getByRole('tab', { selected: true })).toHaveAttribute(
        'aria-controls',
        screen.getByRole('tabpanel').id,
      )
    }
  })

  test('a page change goes through a view transition when motion is on', async () => {
    const start = vi.fn((update: () => void | Promise<void>) => {
      void update()
      return { ready: Promise.resolve(), finished: Promise.resolve() }
    })
    ;(document as unknown as { startViewTransition: unknown }).startViewTransition = start
    await startSkippingIntro()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Settings' }))
    expect(start).toHaveBeenCalledTimes(1)
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Settings')
  })

  test('nothing but the tabs is in the tab list, and the line under them is no tab', async () => {
    await startPlain()
    const list = screen.getByRole('tablist')
    expect(within(list).getAllByRole('tab')).toHaveLength(6)
    expect(list.querySelector('.ul')).not.toBeNull()
    expect(within(list).queryByText('Discord')).not.toBeInTheDocument()
  })

  test('the state and the version are in the bar on Play, at the foot of the other pages: said once', async () => {
    await startPlain()
    const bar = document.querySelector('header')!
    expect(within(bar).getByTestId('status-chip')).toBeInTheDocument()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Settings' }))
    expect(within(bar).queryByTestId('status-chip')).not.toBeInTheDocument()
    expect(screen.getAllByTestId('status-chip')).toHaveLength(1)
  })

  // withViewTransition replays a press lost to a page change only where what was seen is what the click would hit.
  test('for a press lost to a page change, the tab list is marked as moving and the page panel as coming in', async () => {
    await startPlain()
    expect(screen.getByRole('tablist')).toHaveAttribute('data-vt-moves')
    expect(screen.getByRole('tabpanel')).toHaveAttribute('data-vt-enters')
  })

  test('with motion off the page changes at once, without a view transition', async () => {
    const start = vi.fn()
    ;(document as unknown as { startViewTransition: unknown }).startViewTransition = start
    await startPlain()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Settings' }))
    expect(start).not.toHaveBeenCalled()
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Settings')
  })
})

/** Motion on, intro skipped: where the view transition matters. */
async function startSkippingIntro() {
  const t = await start()
  await fireEvent.pointerDown(screen.getByTestId('intro'))
  return t
}

describe('language', () => {
  test('the language of the saved configuration shows', async () => {
    await startPlain({
      bootstrap: (b) => ({ ...b, config: { ...b.config, language: 'fr' } }),
    })
    expect(screen.getByRole('tab', { name: 'Jouer' })).toBeInTheDocument()
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Prêt')
    expect(document.documentElement.lang).toBe('fr')
  })

  test('an empty language follows the system', async () => {
    await startPlain()
    expect(screen.getByRole('tab', { name: 'Play' })).toBeInTheDocument()
  })
})

describe('theme and motion', () => {
  test('the preset mandy is the sunset theme on the document', async () => {
    await startPlain({
      bootstrap: (b) => ({ ...b, config: { ...b.config, theme: { ...b.config.theme, preset: 'mandy' } } }),
    })
    expect(document.documentElement.dataset.theme).toBe('sunset')
  })

  test('another preset shows its own theme, and the theme follows the settings live', async () => {
    await startPlain({
      bootstrap: (b) => ({ ...b, config: { ...b.config, theme: { ...b.config.theme, preset: 'ember' } } }),
    })
    expect(document.documentElement.dataset.theme).toBe('ember')
    stores.settings.setTheme('ocean')
    flushSync()
    expect(document.documentElement.dataset.theme).toBe('ocean')
  })

  test('motion off: data-motion is off and the video is paused', async () => {
    await startPlain({ reduced: true })
    expect(stores.motion.animate).toBe(false)
    expect(document.documentElement.dataset.motion).toBe('off')
    const video = document.querySelector('video')
    expect(video).not.toBeNull()
    expect(video?.paused).toBe(true)
  })

  test('motion on: data-motion is on and the video plays on PLAY, not on the other pages', async () => {
    await startSkippingIntro()
    expect(document.documentElement.dataset.motion).toBe('on')
    expect(document.querySelector('video')?.paused).toBe(false)
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Log' }))
    expect(document.querySelector('video')?.paused).toBe(true)
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Play' }))
    expect(document.querySelector('video')?.paused).toBe(false)
  })

  test('a run that starts stops the motion at once: data-motion goes off and the video pauses', async () => {
    const t = await startSkippingIntro()
    expect(document.documentElement.dataset.motion).toBe('on')
    expect(document.querySelector('video')?.paused).toBe(false)
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(stores.run.state.kind).toBe('starting')
    expect(document.documentElement.dataset.motion).toBe('off')
    expect(document.querySelector('video')?.paused).toBe(true)
  })

  test('the video is dimmed while the game plays', async () => {
    const t = await startPlain()
    const video = document.querySelector('video') as HTMLVideoElement
    expect(video).not.toHaveClass('dim')
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(video).not.toHaveClass('dim')
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
    expect(video).toHaveClass('dim')
  })

  test('each other page shows its own still, and PLAY shows none', async () => {
    await startPlain()
    const frame = screen.getByTestId('app-frame')
    expect(frame).toHaveAttribute('data-page', 'play')
    expect(document.querySelector('.still')).toBeNull()
    await userEvent.setup().click(screen.getByRole('tab', { name: /PC Setup/ }))
    expect(frame).toHaveAttribute('data-page', 'setup')
    expect(document.querySelector('.still.setup')).not.toBeNull()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Log' }))
    expect(document.querySelector('.still.console')).not.toBeNull()
    expect(document.querySelector('.still.setup')).toBeNull()
  })
})

describe('zoom', () => {
  const size = (w: number, h: number) => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: w })
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: h })
  }
  afterEach(() => size(1024, 768))

  test('the frame zoom follows zoomFor: window 1560 x 1050 is 1.5, and the frame is that much smaller', async () => {
    size(1560, 1050)
    await startPlain()
    const frame = screen.getByTestId('app-frame')
    expect(frame.style.zoom).toBe('1.5')
    expect(frame.style.width).toBe('1040px')
    // What the bar's spaces go by: the frame, not the window (vw).
    expect(frame.style.getPropertyValue('--hundredth')).toBe('10.4px')
    expect(frame.style.height).toBe('700px')
  })

  test('the zoom follows the window when it is resized', async () => {
    size(1040, 700)
    await startPlain()
    const frame = screen.getByTestId('app-frame')
    expect(frame.style.zoom).toBe('1')
    size(2080, 1400)
    window.dispatchEvent(new Event('resize'))
    flushSync()
    expect(frame.style.zoom).toBe('1.5')
  })

  test('a chosen interface size wins over the window', async () => {
    localStorage.setItem('mandy.uiScale', '0.9')
    size(1560, 1050)
    await startPlain()
    expect(screen.getByTestId('app-frame').style.zoom).toBe('0.9')
  })

  test('the window caps a chosen size: the frame is never smaller than 1040 x 700 CSS pixels', async () => {
    localStorage.setItem('mandy.uiScale', '1.5')
    size(1040, 700)
    await startPlain()
    const frame = screen.getByTestId('app-frame')
    expect(frame.style.zoom).toBe('1')
    expect(frame.style.width).toBe('1040px')
    expect(frame.style.height).toBe('700px')
  })

  test('the minimum window (820 x 560) keeps the 1040 px frame at zoom 820 / 1040', async () => {
    size(820, 560)
    await startPlain()
    const frame = screen.getByTestId('app-frame')
    expect(Number(frame.style.zoom)).toBeCloseTo(820 / 1040)
    expect(parseFloat(frame.style.width)).toBeCloseTo(1040)
    expect(parseFloat(frame.style.height)).toBeGreaterThanOrEqual(700)
  })
})

describe('window buttons', () => {
  test('minimise, maximise and close call their window controls', async () => {
    const t = await startPlain()
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'Minimize' }))
    await user.click(screen.getByRole('button', { name: 'Maximize' }))
    await user.click(screen.getByRole('button', { name: 'Close' }))
    expect(t.windowCalls).toEqual({ minimize: 1, toggleMaximize: 1, close: 1 })
  })

  test('the maximise button shows restore while the window is maximised, read again after each resize', async () => {
    const t = await startPlain({ maximized: true })
    expect(await screen.findByRole('button', { name: 'Restore' })).toBeInTheDocument()
    t.setMaximized(false)
    expect(await screen.findByRole('button', { name: 'Maximize' })).toBeInTheDocument()
    t.setMaximized(true)
    expect(await screen.findByRole('button', { name: 'Restore' })).toBeInTheDocument()
  })

  test('the top bar is a drag region (the double click that maximises is Tauri’s own)', async () => {
    await startPlain()
    expect(document.querySelector('header')).toHaveAttribute('data-tauri-drag-region')
    // The tabs' part takes all the room the bar has left: without it only the bar's left end moved the window.
    for (const part of ['.tabs-slot', '.tabs', '.right'])
      expect(document.querySelector(`header ${part}`), part).toHaveAttribute('data-tauri-drag-region')
    expect(document.querySelectorAll('header button[data-tauri-drag-region]')).toHaveLength(0)
  })
})

describe('intro', () => {
  test('reduced motion: no intro', async () => {
    await startPlain({ reduced: true })
    expect(screen.queryByTestId('intro')).not.toBeInTheDocument()
    expect(screen.getByTestId('app-frame')).not.toHaveClass('introing')
  })

  test('with motion the intro plays, and a click removes it', async () => {
    await start()
    const frame = screen.getByTestId('app-frame')
    const intro = screen.getByTestId('intro')
    expect(frame).toHaveClass('introing')
    await fireEvent.pointerDown(intro)
    expect(screen.queryByTestId('intro')).not.toBeInTheDocument()
    expect(frame).not.toHaveClass('introing')
  })

  test('a tab is not followed while the intro plays (a click alone, without the press that skips it)', async () => {
    await start()
    fireEvent.click(screen.getByRole('tab', { name: 'Log' }))
    expect(screen.getByRole('tab', { name: 'Play' })).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByTestId('app-frame')).toHaveAttribute('data-page', 'play')
  })

  test('a click anywhere on the window skips it too', async () => {
    await start()
    await fireEvent.pointerDown(screen.getByRole('tablist'))
    expect(screen.queryByTestId('intro')).not.toBeInTheDocument()
  })

  test('the interface comes in at 1.35 s and the intro ends at 2.3 s on its own', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const t = testBackend()
    render(App, { backend: t.backend, motionEnv: env(false) })
    await vi.advanceTimersByTimeAsync(10)
    const frame = screen.getByTestId('app-frame')
    expect(frame).toHaveClass('introing')
    expect(frame).not.toHaveClass('uiin')
    await vi.advanceTimersByTimeAsync(1330)
    expect(frame).not.toHaveClass('uiin')
    await vi.advanceTimersByTimeAsync(40)
    expect(frame).toHaveClass('uiin')
    expect(frame).toHaveClass('introing')
    await vi.advanceTimersByTimeAsync(910)
    expect(screen.getByTestId('intro')).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(40)
    expect(screen.queryByTestId('intro')).not.toBeInTheDocument()
    expect(frame).not.toHaveClass('introing')
  })
})

/** The badge tests count the checks they give: no runtime package in the answer. */
const noPackages = { runtimeStatus: () => Promise.resolve([]) }

describe('setup badge and live dot', () => {
  test('the PC SETUP badge counts the warn and bad checks', async () => {
    await startPlain({ scenario: 'setup-problems', commands: noPackages })
    expect(await screen.findByTestId('setup-badge')).toHaveTextContent('2')
    expect(screen.getByRole('tab', { name: /PC Setup/ })).toContainElement(screen.getByTestId('setup-badge'))
  })

  test.each([1, 3, 12])('the badge shows the real count: %i', async (count) => {
    const checks = Array.from({ length: count }, (_, i) => ({
      id: `c${i}`,
      title: `Check ${i}`,
      status: i % 2 === 0 ? ('warn' as const) : ('bad' as const),
      detail: '',
      admin: false,
      reboot: false,
    }))
    checks.push({ id: 'fine', title: 'Fine', status: 'ok' as never, detail: '', admin: false, reboot: false })
    await startPlain({ commands: { ...noPackages, pcChecks: () => Promise.resolve(checks) } })
    expect(await screen.findByTestId('setup-badge')).toHaveTextContent(String(count))
  })

  test('a missing runtime package is in the badge without visiting PC SETUP', async () => {
    const missing = {
      id: 'dlss',
      title: 'DLSS',
      detail: '',
      folder: 'dlss',
      status: 'Missing' as const,
      missing: [],
      mismatched: [],
    }
    await startPlain({
      commands: {
        runtimeStatus: () => Promise.resolve([missing]),
        // An NVIDIA card (DLSS is for it), and the install at start failed (offline).
        hardwareInfo: () => Promise.resolve({ gpu: 'NVIDIA GeForce RTX 4070', vramBytes: 1, logicalCores: 8, os: 'W' }),
        installRuntimes: () => Promise.reject(new Error('offline')),
      },
    })
    expect(await screen.findByTestId('setup-badge')).toHaveTextContent('1')
    expect(screen.getByRole('tab', { name: 'Play' })).toHaveAttribute('aria-selected', 'true')
  })

  test('no badge at 0', async () => {
    await startPlain({ commands: noPackages })
    await waitFor(() => expect(stores.setup.checks.length).toBeGreaterThan(0))
    expect(screen.queryByTestId('setup-badge')).not.toBeInTheDocument()
  })

  test('the live dot on Log exists only while a run is active, and blinks as a loop', async () => {
    const t = await startPlain()
    expect(screen.queryByTestId('live-dot')).not.toBeInTheDocument()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    const dot = screen.getByTestId('live-dot')
    expect(dot).toHaveClass('loop')
    expect(screen.getByRole('tab', { name: 'Log' })).toContainElement(dot)
    t.emit.status(processStatus({ active: false, message: 'Stopped' }))
    flushSync()
    expect(screen.queryByTestId('live-dot')).not.toBeInTheDocument()
  })

  test('the live dot shows while preparing shaders and while playing', async () => {
    const t = await startPlain()
    t.emit.status(processStatus({ kind: 'shaders', message: 'Starting shaders' }))
    t.emit.status(processStatus({ kind: 'shaders', message: '@shaders 90', done: 5, total: 10 }))
    flushSync()
    expect(stores.run.state.kind).toBe('preparing')
    expect(screen.getByTestId('live-dot')).toBeInTheDocument()
    t.emit.status(processStatus({ kind: 'shaders', active: false, message: '' }))
    flushSync()
    expect(screen.queryByTestId('live-dot')).not.toBeInTheDocument()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
    expect(screen.getByTestId('live-dot')).toBeInTheDocument()
  })

  test('no live dot while the game is stopping', async () => {
    const t = await startPlain()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    void stores.run.stop()
    flushSync()
    expect(stores.run.state.kind).toBe('stopping')
    expect(screen.queryByTestId('live-dot')).not.toBeInTheDocument()
  })

  test('the diagnostic badge shows with diagnostic mode', async () => {
    await startPlain()
    expect(screen.queryByText('Diagnostic mode')).not.toBeInTheDocument()
    stores.setup.diagnostic = true
    flushSync()
    expect(screen.getByText('Diagnostic mode')).toBeInTheDocument()
  })
})

describe('status chip', () => {
  test('Ready, ok, on the ready screen', async () => {
    await startPlain()
    const chip = screen.getByTestId('status-chip')
    expect(chip).toHaveTextContent('Ready')
    expect(chip).toHaveAttribute('data-tone', 'ok')
  })

  test('Launching while the game starts, then Playing with the session time', async () => {
    const t = await startPlain()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Launching')
    expect(screen.getByTestId('status-chip')).toHaveAttribute('data-tone', 'busy')
  })

  test('a bar too short for its words shows their number, or its dot alone: never a letter or two of them', async () => {
    let room = 200
    const wide = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => room)
    const text = vi.spyOn(HTMLElement.prototype, 'scrollWidth', 'get').mockImplementation(function (this: HTMLElement) {
      return (this.textContent?.length ?? 0) * 6
    })
    try {
      const t = await startPlain({ scenario: 'first-start' })
      const chip = screen.getByTestId('status-chip')
      const step = (done: number): void => {
        t.emit.status(processStatus({ kind: 'shaders', message: '@shaders 30', done, total: 10 }))
        flushSync()
      }
      step(5)
      expect(chip).toHaveAttribute('data-shows', 'words')
      room = 30
      step(6)
      expect(chip).toHaveAttribute('data-shows', 'number')
      expect(chip.querySelector('.brief')).toHaveTextContent(/^60%$/)
      room = 10
      step(7)
      expect(chip).toHaveAttribute('data-shows', 'dot')
      expect(chip).toHaveAttribute('title', 'Compiling shaders · 70%')
    } finally {
      wide.mockRestore()
      text.mockRestore()
    }
  })

  test('a screen reader hears a prepared PLAY: Launching, then Playing', async () => {
    const t = await startPlain({ scenario: 'ready' })
    const live = within(screen.getByTestId('status-chip')).getByRole('status')
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(live).toHaveTextContent(/^Launching$/)
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(live).toHaveTextContent(/^Playing$/)
  })

  test('a screen reader hears a first start change state: Compiling shaders from the start (never Launching), Playing (no clock, no percentage)', async () => {
    const t = await startPlain({ scenario: 'first-start' })
    const live = within(screen.getByTestId('status-chip')).getByRole('status')
    expect(live).toHaveTextContent(/^Not ready$/)
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(live).toHaveTextContent(/^Compiling shaders$/)
    t.emit.status(processStatus({ kind: 'play', message: '@shaders 120', done: 5, total: 10 }))
    flushSync()
    expect(live).toHaveTextContent(/^Compiling shaders$/)
    t.emit.status(processStatus({ kind: 'play', message: '@shaders 110', done: 6, total: 10 }))
    flushSync()
    expect(live).toHaveTextContent(/^Compiling shaders$/)
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
    expect(live).toHaveTextContent(/^Playing$/)
  })

  test('a Compile only names the step it is on: shaders, then pipelines, for the eye and the screen reader', async () => {
    const t = await startPlain({ scenario: 'first-start' })
    const chip = screen.getByTestId('status-chip')
    const live = within(chip).getByRole('status')
    t.emit.status(processStatus({ kind: 'shaders', message: '@shaders 30', done: 5, total: 10 }))
    flushSync()
    expect(chip).toHaveTextContent('Compiling shaders · 50%')
    expect(live).toHaveTextContent(/^Compiling shaders$/)
    t.emit.status(processStatus({ kind: 'shaders', message: '@pipelines 20', done: 69, total: 100 }))
    flushSync()
    expect(chip).toHaveTextContent('Compiling pipelines · 69%')
    expect(live).toHaveTextContent(/^Compiling pipelines$/)
  })

  test('a screen reader reads the chip’s words once (the live region), not the visible text as well', async () => {
    const t = await startPlain()
    const chip = screen.getByTestId('status-chip')
    /** The chip's text as a screen reader gets it: what is not under aria-hidden. */
    const heard = (): string[] => {
      const out: string[] = []
      const walk = document.createTreeWalker(chip, NodeFilter.SHOW_TEXT)
      for (let node = walk.nextNode(); node; node = walk.nextNode()) {
        const text = node.textContent?.trim() ?? ''
        if (text !== '' && !node.parentElement?.closest('[aria-hidden="true"]')) out.push(text)
      }
      return out
    }
    expect(heard()).toEqual(['Ready'])
    t.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(heard()).toEqual(['Launching'])
  })

  test('the first run says setup is needed', async () => {
    await startPlain({ scenario: 'first-run' })
    expect(screen.getByTestId('status-chip')).toHaveTextContent('Setup needed')
    expect(screen.getByTestId('status-chip')).toHaveAttribute('data-tone', 'idle')
  })
})

describe('version and update', () => {
  test('the version label shows v and the app version', async () => {
    await startPlain()
    expect(screen.getByRole('button', { name: 'v2.0.0' })).toBeInTheDocument()
    expect(screen.queryByTestId('update-pill')).not.toBeInTheDocument()
  })

  test('an update replaces the label with the pill; Update and restart installs', async () => {
    const t = await startPlain({ scenario: 'update-ready' })
    const pill = await screen.findByTestId('update-pill')
    expect(pill).toHaveTextContent('Update 1.10.0')
    expect(screen.queryByRole('button', { name: 'v2.0.0' })).not.toBeInTheDocument()
    await userEvent.setup().click(pill)
    const card = screen.getByRole('dialog', { name: 'Mandy 1.10.0' })
    expect(card).toHaveTextContent('12 MB · checked with SHA-256')
    await userEvent.setup().click(within(card).getByRole('button', { name: 'Update and restart' }))
    expect(t.calls.installUpdate).toHaveLength(1)
  })

  test('on Linux the button says Update: the launcher does not restart', async () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
    await startPlain({ scenario: 'update-ready' })
    await userEvent.setup().click(await screen.findByTestId('update-pill'))
    const card = screen.getByRole('dialog', { name: 'Mandy 1.10.0' })
    expect(within(card).getByRole('button', { name: 'Update' })).toBeInTheDocument()
    expect(card).not.toHaveTextContent('restart')
    agent.mockRestore()
  })

  test('Later closes the card, and a press outside does too', async () => {
    await startPlain({ scenario: 'update-ready' })
    const user = userEvent.setup()
    await user.click(await screen.findByTestId('update-pill'))
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Later' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await user.click(screen.getByTestId('update-pill'))
    await user.click(screen.getByTestId('app-frame'))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  test('Escape closes the card, unless a control inside already used it', async () => {
    await startPlain({ scenario: 'update-ready' })
    await userEvent.setup().click(await screen.findByTestId('update-pill'))
    const card = screen.getByRole('dialog')
    // A control inside that takes Escape for itself (a list it closes, a key capture) marks the key as used.
    card.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') event.preventDefault()
    })
    await fireEvent.keyDown(within(card).getByRole('button', { name: 'Later' }), { key: 'Escape' })
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  test('Update and restart is disabled while a check is in flight', async () => {
    let release: () => void = () => {}
    let slow = false
    const t = testBackend({ scenario: 'update-ready' })
    const original = t.backend.commands.checkUpdate
    t.backend.commands.checkUpdate = () =>
      slow ? new Promise((resolve) => (release = () => resolve(original()))) : original()
    render(App, { backend: t.backend, motionEnv: env(true), onready: (s: Stores) => (stores = s) })
    const user = userEvent.setup()
    await user.click(await screen.findByTestId('update-pill'))
    slow = true
    const checking = stores.update.check()
    flushSync()
    expect(screen.getByRole('button', { name: 'Update and restart' })).toBeDisabled()
    release()
    await checking
    flushSync()
    expect(screen.getByRole('button', { name: 'Update and restart' })).toBeEnabled()
  })

  test('the card shows the download progress while installing', async () => {
    const t = await startPlain({
      scenario: 'update-ready',
      commands: { installUpdate: () => new Promise(() => {}) },
    })
    const user = userEvent.setup()
    await user.click(await screen.findByTestId('update-pill'))
    await user.click(screen.getByRole('button', { name: 'Update and restart' }))
    expect(t.calls.installUpdate).toHaveLength(1)
    expect(screen.getByRole('dialog')).toHaveTextContent('Preparing the update…')
    expect(screen.queryByRole('button', { name: 'Later' })).not.toBeInTheDocument()
  })

  test('the card follows the install’s progress events: the download in MB with its bar, then each stage', async () => {
    const MB = 1024 * 1024
    const t = await startPlain({
      scenario: 'update-ready',
      commands: { installUpdate: () => new Promise(() => {}) },
    })
    const user = userEvent.setup()
    await user.click(await screen.findByTestId('update-pill'))
    await user.click(screen.getByRole('button', { name: 'Update and restart' }))
    const card = screen.getByRole('dialog')
    const bar = () => card.querySelector<HTMLElement>('.bar i')?.style.transform
    const step = (stage: string, bytes = 0, total: number | null = null) => {
      t.emit.updateProgress({ stage, message: stage, bytes, total })
      flushSync()
    }
    step('downloading', 3 * MB, 12 * MB)
    expect(card).toHaveTextContent('Downloading · 3 of 12 MB')
    expect(bar()).toBe('scaleX(0.25)')
    step('downloading', 5 * MB)
    expect(card).toHaveTextContent('Downloading…')
    expect(bar()).toBe('scaleX(0)')
    step('verifying')
    expect(card).toHaveTextContent('Verifying the download…')
    expect(bar()).toBe('scaleX(1)')
    step('installing')
    expect(card).toHaveTextContent('Installing…')
    step('restarting')
    expect(card).toHaveTextContent('Restarting…')
    expect(screen.queryByRole('button', { name: 'Update and restart' })).not.toBeInTheDocument()
  })

  test('a failed install raises an error notice with the reason', async () => {
    await startPlain({
      scenario: 'update-ready',
      commands: { installUpdate: () => Promise.reject(new Error('disk full')) },
    })
    const user = userEvent.setup()
    await user.click(await screen.findByTestId('update-pill'))
    await user.click(screen.getByRole('button', { name: 'Update and restart' }))
    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('The update failed')
    expect(alert).toHaveTextContent('disk full')
  })

  test('a click on the version checks; the label says so, then Up to date for 3 s', async () => {
    let release: () => void = () => {}
    let gate = false
    const info = {
      currentVersion: '2.0.0',
      latestVersion: '2.0.0',
      updateAvailable: false,
      releaseName: '',
      releaseUrl: '',
      notes: '',
      assetSize: null,
    }
    await startPlain({
      commands: {
        checkUpdate: () => (gate ? new Promise((resolve) => (release = () => resolve(info))) : Promise.resolve(info)),
      },
    })
    await waitFor(() => expect(stores.update.state.kind).toBe('up-to-date'))
    gate = true
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    fireEvent.click(screen.getByRole('button', { name: 'v2.0.0' }))
    flushSync()
    expect(stores.update.state.kind).toBe('checking')
    expect(screen.getByRole('button', { name: 'Checking…' })).toBeInTheDocument()
    release()
    await vi.advanceTimersByTimeAsync(0)
    expect(screen.getByRole('button', { name: 'Up to date' })).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(2900)
    expect(screen.getByRole('button', { name: 'Up to date' })).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(200)
    expect(screen.getByRole('button', { name: 'v2.0.0' })).toBeInTheDocument()
  })

  test('the version shows the older ones still online; one is asked about before it goes in', async () => {
    const installZip = vi.fn(async () => null)
    await startPlain({
      commands: {
        installZip,
        olderVersions: async () => [
          { version: '2.2.1', date: '2026-12-25' },
          { version: '2.1.4', date: '2026-12-21' },
        ],
      },
    })
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'v2.0.0' }))
    const card = await screen.findByTestId('older-versions')
    expect(card).toHaveTextContent('Your saves stay')
    expect([...card.querySelectorAll('li b')].map((item) => item.textContent)).toEqual(['2.0.0', '2.2.1', '2.1.4'])
    expect(card).toHaveTextContent('Dec 21')
    await user.keyboard('{Escape}')
    expect(screen.queryByTestId('older-versions')).not.toBeInTheDocument()
    await waitFor(() => expect(stores.update.state.kind).toBe('up-to-date'))
    await user.click(screen.getByRole('button', { name: /v2\.0\.0|Up to date/ }))
    await user.click(await screen.findByRole('button', { name: /^2\.1\.4/ }))
    expect(screen.queryByTestId('older-versions')).not.toBeInTheDocument()
    const asked = await screen.findByTestId('given-zip')
    expect(asked).toHaveTextContent('Mandy 2.1.4')
    expect(asked).toHaveTextContent('This version is older than yours')
    expect(installZip).not.toHaveBeenCalled()
  })

  test('on Linux the launcher goes on after an older version, and offers the way up again', async () => {
    let inUse = '2.0.0'
    await startPlain({
      commands: {
        olderVersions: async () => [{ version: '1.9.0', date: '2026-12-21' }],
        installZip: async () => {
          inUse = '1.9.0'
          return stores.settings.config.paths.leonidaExe
        },
        checkUpdate: async () => ({
          currentVersion: inUse,
          latestVersion: '2.0.0',
          updateAvailable: inUse !== '2.0.0',
          releaseName: '',
          releaseUrl: '',
          notes: '',
          assetSize: null,
        }),
      },
    })
    const user = userEvent.setup()
    await waitFor(() => expect(stores.update.state.kind).toBe('up-to-date'))
    await user.click(screen.getByRole('button', { name: 'v2.0.0' }))
    await user.click(await screen.findByRole('button', { name: /^1\.9\.0/ }))
    await screen.findByTestId('given-zip')
    await user.click(screen.getByRole('button', { name: /anyway/i }))
    expect(await screen.findByTestId('update-pill')).toHaveTextContent('2.0.0')
    expect(screen.queryByTestId('given-zip')).not.toBeInTheDocument()
  })

  test('a failed manual check raises an error notice', async () => {
    await startPlain({ commands: { checkUpdate: () => Promise.reject(new Error('offline')) } })
    await waitFor(() => expect(stores.update.state.kind).toBe('failed'))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    await userEvent.setup().click(screen.getByRole('button', { name: 'v2.0.0' }))
    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('Could not check for updates')
    expect(alert).toHaveTextContent('offline')
  })

  test('no host in reach: no update on offer, and a click says why', async () => {
    const gone =
      '[unreachable] at git.forge.example/team/mandy;: [unreachable] No place can be reached: Connecting to https://x'
    await startPlain({ commands: { checkUpdate: () => Promise.reject(new Error(gone)) } })
    await waitFor(() => expect(stores.update.state.kind).toBe('failed'))
    expect(screen.queryByTestId('update-pill')).not.toBeInTheDocument()
    await userEvent.setup().click(screen.getByRole('button', { name: 'v2.0.0' }))
    // Said, and not as an error: the game needs none of them.
    const notice = (await screen.findByText(/^Mandy’s sites do not answer\./)).closest('.notice')
    expect(notice).toHaveTextContent('You can play as usual.')
    expect(notice).toHaveTextContent('The last known addresses: git.forge.example/team/mandy')
    expect(notice).not.toHaveTextContent('[unreachable]')
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})

/**
 * The app's styles in the document, compiled as the app compiles them (scoped selectors), for the tests that read
 * computed styles. Returns the undo.
 */
function styleApp(): () => void {
  const srcDir = resolve(dirname(fileURLToPath(import.meta.url)), '..')
  const walk = (dir: string): string[] =>
    readdirSync(dir).flatMap((name) => {
      const path = join(dir, name)
      return statSync(path).isDirectory() ? walk(path) : [path]
    })
  const css = walk(srcDir).map((file) => {
    if (file.endsWith('.css')) return readFileSync(file, 'utf8')
    if (!file.endsWith('.svelte')) return ''
    return compile(readFileSync(file, 'utf8'), { filename: file, css: 'external', generate: 'client' }).css?.code ?? ''
  })
  const style = document.head.appendChild(document.createElement('style'))
  style.textContent = css.join('\n')
  return () => style.remove()
}

/**
 * Whether `a` paints over `b` in the frame: the z-index of each one's outermost positioned layer below the frame, then
 * the order of the frame's children (a later one paints over an earlier one with the same z-index).
 */
function paintsOver(a: Element, b: Element): boolean {
  const frame = screen.getByTestId('app-frame')
  const layer = (el: Element): [number, number] => {
    let z = 0
    let top = el
    for (let at: Element | null = el; at && at !== frame; at = at.parentElement) {
      const own = getComputedStyle(at).zIndex
      if (own !== '' && own !== 'auto') z = Number(own)
      top = at
    }
    return [z, [...frame.children].indexOf(top)]
  }
  const [za, oa] = layer(a)
  const [zb, ob] = layer(b)
  return za > zb || (za === zb && oa > ob)
}

describe('layers', () => {
  let unstyle = () => {}
  beforeEach(() => (unstyle = styleApp()))
  afterEach(() => unstyle())

  test('the open update card paints over the notice column (they overlap at the top right)', async () => {
    await startPlain({ scenario: 'update-ready' })
    stores.notices.push({ tone: 'error', title: 'Something failed' })
    await userEvent.setup().click(await screen.findByTestId('update-pill'))
    expect(paintsOver(screen.getByRole('dialog'), screen.getByTestId('notice-host'))).toBe(true)
  })

  test('only the update card lifts the bar over the notices: another control of the bar that says it is expanded does not', async () => {
    await startPlain()
    const bar = screen.getByRole('tablist').closest('header') as HTMLElement
    const before = getComputedStyle(bar).zIndex
    // A control the bar may get later (a menu button, a select): its own list must not lift the whole bar.
    const other = document.createElement('button')
    other.setAttribute('aria-expanded', 'true')
    bar.append(other)
    expect(getComputedStyle(bar).zIndex).toBe(before)
  })

  // So the press that ends the intro reaches the control under it once the interface is seen (no click is lost then);
  // before that the bar and the page are unseen and the press only ends the intro.
  test('once the interface comes in during the intro, the top bar and the page paint over the intro and its scene', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    render(App, { backend: testBackend().backend, motionEnv: env(false) })
    await vi.advanceTimersByTimeAsync(UI_IN_MS + 10)
    expect(screen.getByTestId('app-frame')).toHaveClass('introing', 'uiin')
    const intro = screen.getByTestId('intro')
    const world = document.querySelector('.world') as Element
    for (const part of [screen.getByRole('tablist'), screen.getByRole('tabpanel')]) {
      expect(paintsOver(part, intro), `${part.getAttribute('role')} over the intro`).toBe(true)
      expect(paintsOver(part, world), `${part.getAttribute('role')} over the scene`).toBe(true)
    }
  })

  test('the quick settings drawer and its veil still paint over the top bar', async () => {
    await startPlain()
    await userEvent.setup().click(within(screen.getByTestId('under-line')).getByRole('button', { name: 'Change' }))
    const drawer = screen.getByRole('dialog', { name: 'Quick settings' })
    const bar = screen.getByRole('tablist').closest('header') as HTMLElement
    expect(paintsOver(drawer, bar)).toBe(true)
    expect(paintsOver(document.querySelector('.veil') as HTMLElement, bar)).toBe(true)
  })
})

describe('motion off, through the styles', () => {
  let unstyle = () => {}
  beforeEach(() => (unstyle = styleApp()))
  afterEach(() => unstyle())

  test('a run that starts dims the video at once: its 900 ms filter fade runs only while motion is on', async () => {
    const t = await startSkippingIntro()
    const video = document.querySelector('video') as HTMLVideoElement
    expect(getComputedStyle(video).transitionDuration).toBe('0.9s')
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(video).toHaveClass('dim')
    expect(document.documentElement.dataset.motion).toBe('off')
    expect(getComputedStyle(video).transitionDuration).toBe('0s')
  })
})

describe('the PLAY logo, through the styles', () => {
  let unstyle = () => {}
  beforeEach(() => (unstyle = styleApp()))
  afterEach(() => {
    unstyle()
    for (const name of ['x', 'y', 'w', 'h']) document.documentElement.style.removeProperty(`--logo-play-${name}`)
  })

  test('the big logo (the top bar’s mark) and its glow share one box, the --logo-play-* tokens', async () => {
    const root = document.documentElement.style
    root.setProperty('--logo-play-x', '41px')
    root.setProperty('--logo-play-y', '235px')
    root.setProperty('--logo-play-w', '331px')
    root.setProperty('--logo-play-h', '233px')
    await startPlain()
    const box = (el: Element) => {
      const style = getComputedStyle(el)
      return [style.left, style.top, style.width, style.height]
    }
    const mark = screen.getByRole('img', { name: 'Mandy' })
    const glow = document.querySelector('.mfx') as HTMLElement
    expect(box(glow)).toEqual(['41px', '235px', '331px', '233px'])
    expect(box(mark)).toEqual(box(glow))
  })
})

describe('the notice column, through the styles', () => {
  let unstyle = () => {}
  beforeEach(() => (unstyle = styleApp()))
  afterEach(() => unstyle())

  test('the PLAY page’s card group takes no place in the column while it holds no card (no gap above a notice)', async () => {
    await startPlain()
    stores.notices.push({ tone: 'info', title: 'Hello there' })
    flushSync()
    const slot = document.querySelector('[data-notice-slot]') as HTMLElement
    const group = slot.firstElementChild as HTMLElement
    expect(group).not.toBeNull()
    expect(group.querySelector('*')).toBeNull()
    expect(getComputedStyle(group).display).toBe('none')
  })

  test('on PLAY the column stays at the top right, under the top bar (mockup)', async () => {
    await startPlain()
    const host = getComputedStyle(screen.getByTestId('notice-host'))
    expect([host.top, host.right, host.width]).toEqual(['78px', '50px', '470px'])
  })

  // At 1040 x 700 the column at the top right covered PC SETUP's Check again and Fix all (520-990 x 78-134 for a
  // one-line notice over the buttons at 761-990 x 120-156). There it lies over the side column (This PC first), under
  // the head and beside the checks: a notice covers no head button and no row's button.
  test('on PC SETUP the column lies over the side column, under the head, so a notice never covers Check again', async () => {
    await startPlain()
    await userEvent.setup().click(screen.getByRole('tab', { name: /PC Setup/ }))
    await screen.findByRole('heading', { name: 'PC Setup' })
    const host = getComputedStyle(screen.getByTestId('notice-host'))
    const side = getComputedStyle(document.querySelector('.setup .side') as HTMLElement)
    expect([host.top, host.right, host.width]).toEqual([side.top, side.right, side.width])
    expect([host.top, host.right, host.width]).toEqual(['164px', '50px', '288px'])
  })

  // In a side column of 262 px the gave-up warning alone was 211 px tall in English and 286 px in German, and two stacked
  // notices 399 and 528 px (Edge, 1040 x 700). The column ended after 190 px: PLAY's question about missing files had
  // its button below. It ends with the side column, above the bar, and a taller stack scrolls inside it.
  test('on PC SETUP a tall stack of notices scrolls in a column as tall as the side column', async () => {
    await startPlain()
    await userEvent.setup().click(screen.getByRole('tab', { name: /PC Setup/ }))
    await screen.findByRole('heading', { name: 'PC Setup' })
    const host = getComputedStyle(screen.getByTestId('notice-host'))
    expect([host.maxHeight, host.overflowY]).toEqual(['calc(100% - 244px)', 'auto'])
    // Its scroll bar can be taken: the column itself takes the pointer there (it lets it through elsewhere).
    expect(host.pointerEvents).toBe('auto')
  })

  // At 1040 x 700 the column at the top right covered CONSOLE's Copy, Clear and Open logs folder (714-990 x 120-156).
  // There it starts at the log's own top, under the head and the filters' row: a notice covers log lines only.
  test('on CONSOLE the column starts at the log’s top, so a notice never covers Copy, Clear or the filters', async () => {
    await startPlain()
    await userEvent.setup().click(screen.getByRole('tab', { name: 'Log' }))
    await screen.findByRole('heading', { name: 'Log' })
    const host = getComputedStyle(screen.getByTestId('notice-host'))
    const log = getComputedStyle(screen.getByTestId('console-log').parentElement as HTMLElement)
    expect([host.top, host.right]).toEqual([log.top, log.right])
    expect([host.top, host.right, host.width]).toEqual(['210px', '50px', '470px'])
  })
})

describe('notices', () => {
  test('a notice the backend gave at start is shown with the settings file path; dismissing removes it', async () => {
    await startPlain({ bootstrap: (b) => ({ ...b, notice: 'bad json' }) })
    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('bad json')
    expect(alert).toHaveTextContent('C:\\Example\\Config\\launcher.json')
    await userEvent.setup().click(within(alert).getByRole('button', { name: 'Dismiss' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  test('notices pushed by the stores appear in the host', async () => {
    await startPlain()
    stores.notices.push({ tone: 'info', title: 'Hello there' })
    flushSync()
    expect(within(screen.getByTestId('notice-host')).getByRole('status')).toHaveTextContent('Hello there')
  })

  test('an information notice stays while the pointer is over it, then goes 6 s after the pointer left', async () => {
    await startPlain()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    stores.notices.push({ tone: 'info', title: 'Hello there' })
    flushSync()
    const item = screen.getByText('Hello there').closest('[data-notice]') as HTMLElement
    await fireEvent.pointerEnter(item)
    vi.advanceTimersByTime(60_000)
    flushSync()
    expect(screen.getByText('Hello there')).toBeInTheDocument()
    await fireEvent.pointerLeave(item)
    vi.advanceTimersByTime(5999)
    flushSync()
    expect(screen.getByText('Hello there')).toBeInTheDocument()
    vi.advanceTimersByTime(1)
    flushSync()
    expect(screen.queryByText('Hello there')).not.toBeInTheDocument()
  })

  test('an information notice stays while the focus is inside it (its cross), and goes 6 s after the focus left', async () => {
    await startPlain()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    stores.notices.push({ tone: 'info', title: 'Hello there' })
    flushSync()
    const cross = within(screen.getByTestId('notice-host')).getByRole('button', { name: 'Dismiss' })
    cross.focus()
    vi.advanceTimersByTime(60_000)
    flushSync()
    expect(screen.getByText('Hello there')).toBeInTheDocument()
    cross.blur()
    vi.advanceTimersByTime(6000)
    flushSync()
    expect(screen.queryByText('Hello there')).not.toBeInTheDocument()
  })
})

describe('runtimes that install themselves', () => {
  test('a missing package installs itself at start: PC SETUP shows it working, then a notice says it is done', async () => {
    let finish: () => void = () => {}
    const verified = [
      { id: 'sample_b', title: 'Sample runtime B', detail: '', folder: 'b', status: 'Verified' as const },
    ].map((p) => ({ ...p, missing: [], mismatched: [] }))
    const t = await startPlain({
      scenario: 'runtime-missing',
      commands: { installRuntimes: () => new Promise((resolve) => (finish = () => resolve(verified))) },
    })
    await waitFor(() => expect(t.calls.installRuntimes?.map(([, id]) => id)).toEqual(['sample_b']))
    await userEvent.setup().click(screen.getByRole('tab', { name: /PC Setup/ }))
    // On the package's row, and beside PLAY, which waits for it.
    expect(await screen.findAllByText('Installing sample_b…')).toHaveLength(2)
    finish()
    expect(await screen.findByText('Components installed and verified.')).toBeInTheDocument()
    expect(await screen.findByText('All installed')).toBeInTheDocument()
  })

  test('the notice that says they are installed and verified is information without a button: it goes after 6 s', async () => {
    let finish: () => void = () => {}
    const verified = [
      { id: 'sample_b', title: 'Sample runtime B', detail: '', folder: 'b', status: 'Verified' as const },
    ].map((p) => ({ ...p, missing: [], mismatched: [] }))
    const t = await startPlain({
      scenario: 'runtime-missing',
      commands: { installRuntimes: () => new Promise((resolve) => (finish = () => resolve(verified))) },
    })
    await waitFor(() => expect(t.calls.installRuntimes?.map(([, id]) => id)).toEqual(['sample_b']))
    await userEvent.setup().click(screen.getByRole('tab', { name: /PC Setup/ }))
    await screen.findAllByText('Installing sample_b…')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    finish()
    await vi.advanceTimersByTimeAsync(0)
    flushSync()
    const notice = within(screen.getByTestId('notice-host')).getByRole('status')
    expect(notice).toHaveTextContent('Components installed and verified.')
    expect(within(notice).queryByRole('button', { name: /^(?!Dismiss$)/ })).toBeNull()
    await vi.advanceTimersByTimeAsync(5999)
    flushSync()
    expect(screen.getByText('Components installed and verified.')).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(1)
    flushSync()
    expect(screen.queryByText('Components installed and verified.')).not.toBeInTheDocument()
  })
})
