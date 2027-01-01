import { flushSync } from 'svelte'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { RecommendReport } from '../backend/types'
import type { MotionEnv } from './motion.svelte'
import { t } from '../i18n/index.svelte'
import { processStatus, testBackend } from './fixtures/testBackend'
import { createStores, type Stores } from './stores'
import { connectStores } from './wiring.svelte'

/** An environment where nothing stops the motion but the game. */
function openEnv(): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer: () => () => {},
    listen: () => () => {},
    visible: () => true,
    focused: () => Promise.resolve(true),
    onFocusChanged: () => Promise.resolve(() => {}),
    reducedMotion: () => ({ matches: false, onChange: () => () => {} }),
    minimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
  }
}

const made: Stores[] = []

/** A recommend report with one line to change, as `leonida recommend` gives it on a new install. */
const REPORT: RecommendReport = {
  new_install: true,
  answer: null,
  changes: 1,
  hardware: { summary: 'Sample GPU, 12 GB' },
  settings: [
    { key: 'frame_rate', launcher_option: null, current: 'default', proposed: '60', change: true, reason: 'Sample.' },
  ],
}

async function setup(options: Parameters<typeof testBackend>[0] = {}) {
  const t = testBackend(options)
  const boot = await t.backend.commands.bootstrap()
  const stores = createStores(t.backend, boot, { motionEnv: openEnv() })
  made.push(stores)
  return { ...t, boot, stores }
}

afterEach(() => {
  for (const s of made.splice(0)) s.dispose()
})

describe('createStores', () => {
  test('the pages reach the backend commands and dialogs through the stores', async () => {
    const { stores, backend } = await setup()
    expect(stores.dialogs).toBe(backend.dialogs)
    expect(stores.commands).toBe(backend.commands)
  })

  test('every store of the interface is built', async () => {
    const { stores } = await setup()
    for (const name of [
      'run',
      'settings',
      'setup',
      'gamefiles',
      'runtimes',
      'saves',
      'prepare',
      'update',
      'fgTools',
      'ditto',
      'recommend',
      'console',
      'motion',
      'notices',
      'stats',
      'hardware',
    ] as const) {
      expect(stores[name], name).toBeDefined()
    }
    expect(stores.stats.current).toBeNull()
    expect(stores.hardware.current).toBeNull()
  })

  test('there is no bindings store: the keys are set in the game’s own menu (F1), which keeps them in controls.ini', async () => {
    const { stores } = await setup()
    expect('bindings' in stores).toBe(false)
  })

  test('first run: no game folder gives the first-run screen; a refused path keeps it there', async () => {
    const { stores } = await setup({ scenario: 'first-run' })
    expect(stores.screen).toBe('first-run')
  })

  test('setup.needsSetup follows the saved paths the backend refused at start, not a refused edit', async () => {
    const { stores } = await setup({
      commands: { checkPath: () => Promise.reject(new BackendError('check_path', 'Not a folder')) },
    })
    // The pipelines' state as the first frame has it (`bootStores` waits for it): unknown until answered.
    await stores.prepare.refresh()
    expect(stores.setup.needsSetup).toBe(false)
    // An edit refused in SETTINGS: the saved game folder is unchanged and still good.
    await stores.settings.setPath('gameDir', 'C:/nowhere')
    expect(stores.settings.pathErrors).toEqual({ gameDir: 'Not a folder' })
    expect(stores.setup.needsSetup).toBe(false)
    expect(stores.screen).toBe('ready')
    // The saved paths refused at start: those lock.
    await stores.settings.checkSavedPaths()
    expect(stores.setup.needsSetup).toBe(true)
    expect(stores.screen).toBe('first-run')
  })

  test('the folder taken in the place of the one chosen is said', async () => {
    const { stores } = await setup({ commands: { gameNear: () => Promise.resolve('D:\\Games\\The game') } })
    expect(await stores.settings.setPath('gameDir', 'D:\\Games')).toBeNull()
    expect(stores.notices.items).toHaveLength(1)
    expect(stores.notices.items[0]?.body).toMatch(/^Mandy uses D:\\Games\\The game: /)
  })

  test('what the stores notify is pushed to the notice store', async () => {
    const { stores } = await setup({ commands: { pcChecks: () => Promise.reject(new Error('checks broke')) } })
    await stores.setup.refresh()
    expect(stores.notices.items).toHaveLength(1)
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'checks broke' })
  })

  test('a run saves the settings first: beforeStart is settings.flush', async () => {
    const order: string[] = []
    const { stores } = await setup({
      commands: {
        saveConfig: () => {
          order.push('saveConfig')
          return Promise.resolve()
        },
        startProcess: () => {
          order.push('startProcess')
          return Promise.resolve()
        },
      },
    })
    stores.settings.setLaunch('displayMode', 'windowed')
    await stores.run.play()
    expect(order).toEqual(['saveConfig', 'startProcess'])
  })

  test('a game setting changed a moment ago is written before the game starts', async () => {
    const order: string[] = []
    const { stores } = await setup({
      commands: {
        saveSettings: (_dir: string, changes: Record<string, string>) => {
          order.push('saveSettings')
          return Promise.resolve(changes)
        },
        startProcess: () => {
          order.push('startProcess')
          return Promise.resolve()
        },
      },
    })
    stores.settings.setValue('upscaler', 'dlss')
    await stores.run.play()
    expect(order).toEqual(['saveSettings', 'startProcess'])
  })

  test('PLAY on a first start says Starting while the settings are saved, and the compile screen once the start is sent', async () => {
    const save: { release?: () => void } = {}
    const { stores, calls } = await setup({
      scenario: 'first-start',
      commands: {
        saveSettings: (_dir: string, changes: Record<string, string>) =>
          new Promise<Record<string, string>>((resolve) => (save.release = () => resolve({ ...changes }))),
      },
    })
    await stores.prepare.refresh()
    expect(stores.prepare.state).toBe('not_prepared')
    stores.settings.setValue('upscaler', 'dlss')
    const play = stores.run.play()
    expect(stores.run.state.kind).toBe('starting')
    expect(stores.screen).toBe('starting')
    await vi.waitFor(() => expect(save.release).toBeDefined())
    expect(stores.screen).toBe('starting')
    save.release!()
    await play
    expect(calls.startProcess).toHaveLength(1)
    expect(stores.screen).toBe('compiling-shaders')
  })

  test('PLAY waits while a recommend answer runs (runBlocked reads the recommend store)', async () => {
    let finish: (report: RecommendReport | null) => void = () => undefined
    const { stores, calls } = await setup({
      commands: {
        recommend: (_config, action) =>
          action === 'read' ? Promise.resolve(REPORT) : new Promise((resolve) => (finish = resolve)),
      },
    })
    await stores.recommend.refresh()
    const answer = stores.recommend.apply()
    expect(stores.recommend.busy).toBe(true)
    await stores.run.play()
    expect(calls.startProcess).toBeUndefined()
    expect(stores.run.state.kind).toBe('ready')
    finish(null)
    await answer
    await stores.run.play()
    expect(calls.startProcess).toHaveLength(1)
  })

  test('PLAY and Compile are refused while runtimes install: nothing starts, one notice says why', async () => {
    const { stores, calls } = await setup({ commands: { installRuntimes: () => new Promise(() => {}) } })
    void stores.runtimes.install(null)
    await vi.waitFor(() => expect(stores.runtimes.busy).toBe(true))
    await stores.run.play()
    await stores.run.prepare()
    await stores.run.play()
    expect(calls.startProcess).toBeUndefined()
    expect(calls.saveConfig).toBeUndefined()
    expect(stores.run.state.kind).toBe('ready')
    expect(stores.run.active).toBe(false)
    expect(stores.notices.items.map((n) => [n.tone, n.title])).toEqual([['warn', t('play.notice.runtimes_busy')]])
  })

  test('a recommend answer waits while a start is under way (the settings being saved) and while a profile run is active', async () => {
    let saved: () => void = () => undefined
    const { stores, calls } = await setup({
      commands: {
        recommend: () => Promise.resolve(REPORT),
        saveConfig: () => new Promise<void>((resolve) => (saved = resolve)),
      },
    })
    await stores.recommend.refresh()
    stores.settings.setLaunch('displayMode', 'windowed')
    const started = stores.run.play()
    // PLAY says Starting from the press; the settings are still being saved.
    expect(stores.run.state.kind).toBe('starting')
    await stores.recommend.apply()
    expect(calls.recommend?.map((c) => c[1])).toEqual(['read'])
    saved()
    await started
    stores.run.dismiss()
    stores.profileActive.set(true)
    await stores.recommend.decline()
    expect(calls.recommend?.map((c) => c[1])).toEqual(['read'])
  })

  test('motion stops while the game starts or plays (playing closure reads the run state)', async () => {
    const { stores } = await setup({ commands: { startProcess: () => new Promise(() => {}) } })
    expect(stores.motion.animate).toBe(true)
    void stores.run.play()
    await vi.waitFor(() => expect(stores.run.state.kind).toBe('starting'))
    flushSync()
    expect(stores.motion.animate).toBe(false)
  })

  test('the first install of a zip on Linux gives the window the leonida.exe, and it keeps it', async () => {
    const exe = '/games/mandy/leonida.exe'
    const zip = { path: '/a.zip', version: '2.2.1', currentVersion: '2.2.0', origin: 'official' as const, older: false }
    const { stores, calls } = await setup({
      commands: { lookAtZip: () => Promise.resolve(zip), installZip: () => Promise.resolve(exe) },
    })
    stores.settings.config.paths.leonidaExe = ''
    await stores.givenZip.look(['/a.zip'])
    await stores.givenZip.install()
    expect(stores.givenZip.state.kind).toBe('idle')
    expect(stores.settings.config.paths.leonidaExe).toBe(exe)
    expect((calls.saveConfig?.at(-1)?.[0] as { paths: { leonidaExe: string } }).paths.leonidaExe).toBe(exe)
    expect(stores.notices.items.map((n) => n.title)).toContain(t('update.installed', { version: '2.2.1' }))
  })

  test('an update on offer goes once the same version came as a zip (Linux)', async () => {
    let done = false
    const zip = {
      path: '/a.zip',
      version: '1.10.0',
      currentVersion: '1.9.0',
      origin: 'official' as const,
      older: false,
    }
    const { stores, backend } = await setup({ scenario: 'update-ready' })
    const { commands } = backend
    const offered = commands.checkUpdate
    commands.checkUpdate = async () => ({ ...(await offered()), updateAvailable: !done })
    commands.lookAtZip = () => Promise.resolve(zip)
    commands.installZip = () => {
      done = true
      return Promise.resolve('/games/mandy/leonida.exe')
    }
    await stores.update.check()
    expect(stores.update.state.kind).toBe('available')
    await stores.givenZip.look(['/a.zip'])
    await stores.givenZip.install()
    await vi.waitFor(() => expect(stores.update.state.kind).toBe('up-to-date'))
  })

  test('PLAY during an update says that it restarts, and on Linux only that it is on', async () => {
    const { stores } = await setup({
      scenario: 'update-ready',
      commands: { installUpdate: () => new Promise(() => {}) },
    })
    await stores.update.check()
    void stores.update.install()
    await stores.run.play()
    expect(stores.notices.items.map((n) => n.title)).toEqual([t('play.notice.updating')])
    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
    await stores.run.play()
    agent.mockRestore()
    expect(stores.notices.items.map((n) => n.title)).toEqual([t('play.notice.updating_on')])
  })

  test('a game run that is starting makes the runtime installs and the update wait (processActive reads the run)', async () => {
    const { stores, calls } = await setup({ scenario: 'update-ready' })
    await stores.update.check()
    await stores.run.play()
    expect(stores.run.state.kind).toBe('starting')
    await stores.runtimes.install(null)
    await stores.update.install()
    expect(calls.installRuntimes).toBeUndefined()
    expect(calls.installUpdate).toBeUndefined()
  })

  test('an update waits while a profile run is active, though the run store ignores profile runs', async () => {
    const { stores, calls } = await setup({ scenario: 'update-ready' })
    await stores.update.check()
    stores.profileActive.set(true)
    await stores.update.install()
    expect(calls.installUpdate).toBeUndefined()
    expect(stores.update.state.kind).toBe('available')
    expect(stores.notices.items.map((n) => n.tone)).toEqual(['warn'])
  })

  test('refused update installs show one notice, the latest refusal, not one per click', async () => {
    const { stores, calls } = await setup({
      scenario: 'update-ready',
      commands: { installRuntimes: () => new Promise(() => {}) },
    })
    await stores.update.check()
    stores.profileActive.set(true)
    await stores.update.install()
    await stores.update.install()
    expect(stores.notices.items.map((n) => n.title)).toEqual([t('update.error.process_running')])
    stores.profileActive.set(false)
    void stores.runtimes.install(null)
    await vi.waitFor(() => expect(stores.runtimes.busy).toBe(true))
    await stores.update.install()
    expect(calls.installUpdate).toBeUndefined()
    expect(stores.notices.items.map((n) => n.title)).toEqual([t('update.error.runtime_busy')])
  })

  test('the screen is derived from setup, run, prepare and update', async () => {
    const { stores } = await setup({ scenario: 'update-ready' })
    // Before the pipelines' state is answered the launcher cannot tell (`bootStores` waits for the answer).
    expect(stores.screen).toBe('may-compile')
    await stores.prepare.refresh()
    expect(stores.screen).toBe('ready')
    await stores.update.check()
    expect(stores.screen).toBe('update-ready')
  })

  test('dispose removes the motion budget’s timers and listeners', async () => {
    const counts = { timers: 0, listeners: 0 }
    const env: MotionEnv = {
      ...openEnv(),
      setTimer: () => {
        counts.timers++
        let live = true
        return () => {
          if (live) counts.timers--
          live = false
        }
      },
      listen: () => {
        counts.listeners++
        let live = true
        return () => {
          if (live) counts.listeners--
          live = false
        }
      },
    }
    const t = testBackend()
    const stores = createStores(t.backend, await t.backend.commands.bootstrap(), { motionEnv: env })
    expect(counts.timers).toBeGreaterThan(0)
    expect(counts.listeners).toBeGreaterThan(0)
    stores.dispose()
    expect(counts).toEqual({ timers: 0, listeners: 0 })
  })

  test('dispose stops the timers of the notices that would go by themselves', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      const { stores } = await setup()
      const before = vi.getTimerCount()
      stores.notices.push({ tone: 'info', title: 'Copied' })
      expect(vi.getTimerCount()).toBe(before + 1)
      stores.dispose()
      expect(vi.getTimerCount()).toBe(before)
    } finally {
      vi.useRealTimers()
    }
  })

  test('dispose stops the session clock, even under a reader still mounted', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'setTimeout', 'clearTimeout'] })
    let unmount: (() => void) | undefined
    try {
      const { stores, backend, emit } = await setup()
      const off = await connectStores(stores, backend)
      emit.status(processStatus({ message: 'Starting Play' }))
      emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
      flushSync()
      expect(stores.run.state.kind).toBe('playing')
      expect(stores.session.secs).toBe(0)
      // The clock ticks only for a reader (the status chip in the app).
      expect(vi.getTimerCount()).toBe(0)
      unmount = $effect.root(() => {
        $effect(() => void stores.session.secs)
      })
      flushSync()
      expect(vi.getTimerCount()).toBeGreaterThan(0)
      off()
      stores.dispose()
      expect(vi.getTimerCount()).toBe(0)
    } finally {
      unmount?.()
      vi.useRealTimers()
    }
  })
})

describe('the session clock ticks only while the window is seen (the motion budget’s own window state)', () => {
  /**
   * The stores over the test backend's window, through the real motion env (no `motionEnv`), the game playing and a
   * reader of the session time mounted (the chip in the app). WebView2 in the real exe: `document.hasFocus()` stays
   * true behind another app, so it is stuck at true here.
   */
  async function playingWithReader() {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
    vi.spyOn(document, 'hasFocus').mockReturnValue(true)
    const t = testBackend()
    const stores = createStores(t.backend, await t.backend.commands.bootstrap())
    made.push(stores)
    offs.push(await connectStores(stores, t.backend))
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    expect(stores.run.state.kind).toBe('playing')
    const read: (number | null)[] = []
    offs.push(
      $effect.root(() => {
        $effect(() => void read.push(stores.session.secs))
      }),
    )
    // The window's first answers (focused, not minimised).
    await vi.advanceTimersByTimeAsync(0)
    flushSync()
    expect(vi.getTimerCount()).toBe(1)
    return { ...t, stores, read }
  }

  /** Lets the effects run and the clock's reader count settle (it drops after a microtask). */
  async function settle() {
    await vi.advanceTimersByTimeAsync(0)
    flushSync()
    await vi.advanceTimersByTimeAsync(0)
  }

  const offs: (() => void)[] = []
  afterEach(() => {
    for (const off of offs.splice(0)) off()
    vi.useRealTimers()
    vi.restoreAllMocks()
    Reflect.deleteProperty(document, 'visibilityState')
  })

  test('another app in front (the Tauri window unfocused): no timer, no time; focused again: the right time at once', async () => {
    const t = await playingWithReader()
    t.setFocused(false)
    await settle()
    expect(vi.getTimerCount()).toBe(0)
    expect(t.read.at(-1)).toBeNull()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(t.read.at(-1)).toBeNull()
    t.setFocused(true)
    flushSync()
    expect(t.read.at(-1)).toBe(10)
    expect(vi.getTimerCount()).toBe(1)
  })

  test('minimised (the page still says visible and focused): no timer, no time; restored: the right time at once', async () => {
    const t = await playingWithReader()
    t.setMinimized(true)
    await settle()
    expect(vi.getTimerCount()).toBe(0)
    expect(t.read.at(-1)).toBeNull()
    await vi.advanceTimersByTimeAsync(10_000)
    t.setMinimized(false)
    await settle()
    expect(t.read.at(-1)).toBe(10)
    expect(vi.getTimerCount()).toBe(1)
  })

  test('a launcher started behind another app (not the foreground window, no focus event ever): no timer, no time', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
    vi.spyOn(document, 'hasFocus').mockReturnValue(true)
    const t = testBackend({ commands: { windowIsForeground: () => Promise.resolve(false) } })
    const stores = createStores(t.backend, await t.backend.commands.bootstrap())
    made.push(stores)
    offs.push(await connectStores(stores, t.backend))
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    flushSync()
    const read: (number | null)[] = []
    offs.push(
      $effect.root(() => {
        $effect(() => void read.push(stores.session.secs))
      }),
    )
    await settle()
    expect(stores.motion.seen).toBe(false)
    expect(vi.getTimerCount()).toBe(0)
    expect(read.at(-1)).toBeNull()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(vi.getTimerCount()).toBe(0)
    expect(read.at(-1)).toBeNull()
  })

  test('hidden: no timer, no time; visible again: the right time at once', async () => {
    const t = await playingWithReader()
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
    document.dispatchEvent(new Event('visibilitychange'))
    await settle()
    expect(vi.getTimerCount()).toBe(0)
    expect(t.read.at(-1)).toBeNull()
    await vi.advanceTimersByTimeAsync(10_000)
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
    document.dispatchEvent(new Event('visibilitychange'))
    flushSync()
    expect(t.read.at(-1)).toBe(10)
    expect(vi.getTimerCount()).toBe(1)
  })
})
