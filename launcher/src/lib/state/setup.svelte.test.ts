import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Commands } from '../backend/commands'
import type { Hardware, RuntimeProgress, SetupCheck, Values } from '../backend/types'
import { i18n, t } from '../i18n/index.svelte'
import { testBoot, testConfig } from './fixtures/testConfig'
import { NoticeStore } from './notices.svelte'
import { recommendedPreset, SetupStore } from './setup.svelte'
import { SettingsStore } from './settings.svelte'

function check(id: string, patch: Partial<SetupCheck> = {}): SetupCheck {
  return { id, title: `Title ${id}`, status: 'ok', detail: '', fix: null, admin: false, reboot: false, ...patch }
}

const HARDWARE: Hardware = { gpu: 'RTX 4070', vramBytes: 12 * 2 ** 30, logicalCores: 16, os: 'Windows 11' }

interface Options {
  checks?: SetupCheck[]
  pcFix?: Commands['pcFix']
  cancelPcFix?: Commands['cancelPcFix']
  pcChecks?: Commands['pcChecks']
  hardware?: Hardware | null
  texture?: string
  pathless?: boolean
}

async function setup(options: Options = {}) {
  const config = testConfig()
  if (options.pathless) {
    config.paths.gameDir = ''
    config.paths.leonidaExe = ''
  }
  const settingsCommands = {
    saveConfig: vi.fn(() => Promise.resolve()),
    loadSettings: vi.fn(() => Promise.resolve<Values>(options.texture ? { texture_detail: options.texture } : {})),
    saveSettings: vi.fn((_dir: string, changes: Record<string, string>) => Promise.resolve(changes)),
    checkPath: vi.fn(() => Promise.resolve()),
  }
  const settings = new SettingsStore({ commands: settingsCommands }, testBoot(config))
  await settings.loadValues()
  const pcChecks = vi.fn(options.pcChecks ?? (() => Promise.resolve(options.checks ?? [])))
  const pcFix = vi.fn(options.pcFix ?? ((_config, id: string) => Promise.resolve(`fixed ${id}`)))
  const cancelPcFix = vi.fn(options.cancelPcFix ?? (() => Promise.resolve()))
  const progress = new Set<(p: RuntimeProgress) => void>()
  const onPcFixProgress = vi.fn((h: (p: RuntimeProgress) => void) => {
    progress.add(h)
    return Promise.resolve(() => void progress.delete(h))
  })
  const openLink = vi.fn(() => Promise.resolve())
  const copyInfo = vi.fn(() => Promise.resolve('INFO TEXT'))
  const saveLogs = vi.fn(() => Promise.resolve({ path: 'C:\\logs\\mandy-logs.zip', warning: null as string | null }))
  const openLogs = vi.fn(() => Promise.resolve())
  const notify = vi.fn()
  const store = new SetupStore({
    commands: { pcChecks, pcFix, cancelPcFix, openLink, copyInfo, saveLogs, openLogs },
    events: { onPcFixProgress },
    settings,
    hardware: () => (options.hardware === undefined ? HARDWARE : options.hardware),
    notify,
  })
  return {
    store,
    settings,
    settingsCommands,
    pcChecks,
    pcFix,
    cancelPcFix,
    onPcFixProgress,
    progress,
    openLink,
    copyInfo,
    saveLogs,
    openLogs,
    notify,
  }
}

const writeText = vi.fn<(text: string) => Promise<void>>()

beforeEach(() => {
  i18n.setLang('en')
  writeText.mockReset()
  writeText.mockResolvedValue(undefined)
  Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
})

afterEach(() => {
  vi.restoreAllMocks()
})

describe('SetupStore.refresh', () => {
  test('sends the console from the launch options and the texture detail from settings.ini', async () => {
    const { store, pcChecks, settings } = await setup({ texture: '2 levels down' })
    settings.setLaunch('console', 'series-s')
    await store.refresh()
    expect(pcChecks).toHaveBeenCalledWith(settings.config, 'series-s', '2 levels down')
  })

  test('sends an empty texture when settings.ini has none', async () => {
    const { store, pcChecks, settings } = await setup()
    await store.refresh()
    expect(pcChecks).toHaveBeenCalledWith(settings.config, 'series-x', '')
  })

  test('keeps the checks and loading is true meanwhile', async () => {
    let finish: (c: SetupCheck[]) => void = () => undefined
    const { store, pcChecks } = await setup({ pcChecks: () => new Promise((resolve) => (finish = resolve)) })
    const first = store.refresh()
    expect(store.loading).toBe(true)
    expect(pcChecks).toHaveBeenCalledTimes(1)
    finish([check('gpu')])
    await first
    expect(store.loading).toBe(false)
    expect(store.checks.map((c) => c.id)).toEqual(['gpu'])
  })

  test('refreshes asked while one runs make one more read after it, and every caller waits for that read', async () => {
    const answers: ((c: SetupCheck[]) => void)[] = []
    const { store, pcChecks } = await setup({ pcChecks: () => new Promise((resolve) => answers.push(resolve)) })
    const first = store.refresh()
    const second = store.refresh()
    const third = store.refresh()
    expect(pcChecks).toHaveBeenCalledTimes(1)
    answers[0]?.([check('gpu')])
    await vi.waitFor(() => expect(pcChecks).toHaveBeenCalledTimes(2))
    expect(store.loading).toBe(true)
    answers[1]?.([check('gpu'), check('driver')])
    await Promise.all([first, second, third])
    expect(pcChecks).toHaveBeenCalledTimes(2)
    expect(store.loading).toBe(false)
    expect(store.checks.map((c) => c.id)).toEqual(['gpu', 'driver'])
  })

  test('the check after a fix is not lost to a refresh already running', async () => {
    const answers: ((c: SetupCheck[]) => void)[] = []
    const { store, pcChecks, pcFix } = await setup({
      pcChecks: () => new Promise((resolve) => answers.push(resolve)),
    })
    const running = store.refresh()
    const fixing = store.fix('vc')
    // The fix is applied and asks for its check while the first read still runs.
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(pcFix).toHaveBeenCalledTimes(1)
    answers[0]?.([check('vc', { status: 'bad', fix: 'Install' })])
    await vi.waitFor(() => expect(pcChecks).toHaveBeenCalledTimes(2))
    answers[1]?.([check('vc')])
    await Promise.all([running, fixing])
    expect(store.checks.map((c) => c.status)).toEqual(['ok'])
  })

  test('a rejection raises Rust’s message as an error notice and keeps the old checks', async () => {
    let fail = false
    const { store, notify } = await setup({
      pcChecks: () =>
        fail ? Promise.reject(new BackendError('pc_checks', 'wmi down')) : Promise.resolve([check('gpu')]),
    })
    await store.refresh()
    fail = true
    await store.refresh()
    expect(store.checks).toHaveLength(1)
    expect(store.loading).toBe(false)
    expect(notify).toHaveBeenCalledWith({ tone: 'error', title: t('setup.notice.checks_failed'), body: 'wmi down' })
  })
})

describe('SetupStore counts', () => {
  test('problemCount counts warn and bad only', async () => {
    const { store } = await setup({
      checks: [
        check('a', { status: 'ok' }),
        check('b', { status: 'warn' }),
        check('c', { status: 'bad' }),
        check('d', { status: 'info' }),
      ],
    })
    await store.refresh()
    expect(store.problemCount).toBe(2)
  })

  test('needsSetup follows the game folder and leonida.exe', async () => {
    expect((await setup()).store.needsSetup).toBe(false)
    expect((await setup({ pathless: true })).store.needsSetup).toBe(true)
  })

  test('needsSetup counts a path the backend refused', async () => {
    const config = testConfig()
    const settings = new SettingsStore(
      { commands: { saveConfig: vi.fn(), loadSettings: vi.fn(), saveSettings: vi.fn(), checkPath: vi.fn() } },
      testBoot(config),
    )
    const store = new SetupStore({
      commands: {
        pcChecks: vi.fn(),
        pcFix: vi.fn(),
        cancelPcFix: vi.fn(),
        openLink: vi.fn(),
        copyInfo: vi.fn(),
        saveLogs: vi.fn(),
        openLogs: vi.fn(),
      },
      events: { onPcFixProgress: vi.fn() },
      settings,
      hardware: () => null,
      notify: vi.fn(),
      pathErrors: () => ({ leonidaExe: 'not found' }),
    })
    expect(store.needsSetup).toBe(true)
  })
})

describe('a fix that downloads (Proton, on Linux)', () => {
  const RUNNER = check('runner', { status: 'warn', fix: 'Set up now' })
  const COMPILER = check('d3dcompiler', { status: 'warn', fix: 'Set up now' })
  const at = (id: string, bytes: number): RuntimeProgress => ({ id, message: 'Downloading', bytes, total: 100 })

  /** A pcFix that waits, as the download does, until Stop ends it with the backend's words. */
  function download() {
    let end: (error: Error) => void = () => {}
    return {
      pcFix: () => new Promise<string>((_, reject) => (end = reject)),
      cancelPcFix: () => {
        end(new BackendError('pc_fix', 'Operation canceled'))
        return Promise.resolve()
      },
    }
  }

  test('its progress is told while it runs, for its own check, and no longer', async () => {
    let finish: (text: string) => void = () => {}
    const { store, progress } = await setup({ pcFix: () => new Promise((resolve) => (finish = resolve)) })
    const fixing = store.fix('runner')
    await vi.waitFor(() => expect(progress.size).toBe(1))
    for (const h of progress) h(at('runner', 40))
    expect(store.fixProgress).toEqual(at('runner', 40))
    for (const h of progress) h(at('other', 90))
    expect(store.fixProgress).toEqual(at('runner', 40))
    finish('GE-Proton is ready.')
    await fixing
    expect(store.fixProgress).toBeNull()
    expect(progress.size).toBe(0)
    expect(store.results['runner']).toEqual({ text: 'GE-Proton is ready.', failed: false })
  })

  test('Stop ends it, says nothing on its row, and the ones after it are not started', async () => {
    const { store, pcFix, cancelPcFix, pcChecks, notify } = await setup({ checks: [RUNNER, COMPILER], ...download() })
    await store.refresh()
    const fixing = store.fixAll()
    await vi.waitFor(() => expect(pcFix).toHaveBeenCalledTimes(1))
    const stopping = store.stopFix()
    expect(store.stopping).toBe(true)
    await stopping
    await fixing
    expect(cancelPcFix).toHaveBeenCalledTimes(1)
    expect(pcFix.mock.calls.map((c) => c[1])).toEqual(['runner'])
    expect(store.results).toEqual({})
    expect(store.stopping).toBe(false)
    expect(notify).not.toHaveBeenCalled()
    expect(pcChecks).toHaveBeenCalledTimes(2)
    // It is offered again, and a failure is told again.
    pcFix.mockRejectedValueOnce(new BackendError('pc_fix', 'no network'))
    await store.fix('runner')
    expect(store.results['runner']).toEqual({ text: 'no network', failed: true })
  })

  test('Stop does nothing with no fix under way, and can be pressed again when it could not be sent', async () => {
    const { store, pcFix, cancelPcFix } = await setup({ pcFix: () => new Promise(() => {}) })
    await store.stopFix()
    expect(cancelPcFix).not.toHaveBeenCalled()
    void store.fix('runner')
    await vi.waitFor(() => expect(pcFix).toHaveBeenCalled())
    cancelPcFix.mockRejectedValueOnce(new Error('gone'))
    await store.stopFix()
    expect(store.stopping).toBe(false)
    await store.stopFix()
    expect(cancelPcFix).toHaveBeenCalledTimes(2)
  })

  test('the other fixes listen to nothing', async () => {
    const { store, onPcFixProgress } = await setup()
    await store.fix('pagefile')
    expect(onPcFixProgress).not.toHaveBeenCalled()
  })
})

describe('SetupStore.fixAll', () => {
  const checks = [
    check('pagefile', { status: 'warn', fix: 'Set to System managed', reboot: true }),
    check('gpu', { status: 'warn', fix: 'Open the notice' }),
    check('hags', { status: 'ok' }),
    check('nv_cache', { status: 'warn', fix: 'Set to 10 GB' }),
    check('driver', { status: 'bad', fix: 'Open the page' }),
  ]

  test('applies the fixes in the order of the list, skips the two link checks, and refreshes once at the end', async () => {
    const calls: string[] = []
    const { store, pcFix, pcChecks, notify } = await setup({
      checks,
      pcFix: (_config, id) => {
        calls.push(`fix:${id}`)
        return Promise.resolve('ok')
      },
      pcChecks: () => {
        calls.push('refresh')
        return Promise.resolve(checks)
      },
    })
    await store.refresh()
    calls.length = 0
    await store.fixAll()
    expect(calls).toEqual(['fix:pagefile', 'fix:nv_cache', 'refresh'])
    expect(pcFix).toHaveBeenCalledTimes(2)
    expect(pcChecks).toHaveBeenCalledTimes(2)
    // A restart to do is an action the player must not miss: a warning, which stays until closed.
    expect(notify).toHaveBeenCalledWith({
      tone: 'warn',
      title: t('setup.notice.fixes_applied'),
      body: t('setup.notice.fixes_restart'),
    })
  })

  test('the restart notice is still on screen after 6 s (it does not go by itself)', async () => {
    const { store, notify } = await setup({ checks })
    const notices = new NoticeStore()
    notify.mockImplementation((notice) => void notices.push(notice))
    await store.refresh()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      await store.fixAll()
      vi.advanceTimersByTime(6000)
      vi.advanceTimersByTime(60_000)
      expect(notices.items.map((n) => n.body)).toEqual([t('setup.notice.fixes_restart')])
    } finally {
      vi.useRealTimers()
    }
  })

  test('without a restart in the list the notice has no restart line', async () => {
    const { store, notify } = await setup({ checks: [check('nv_cache', { status: 'warn', fix: 'Set to 10 GB' })] })
    await store.refresh()
    await store.fixAll()
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('setup.notice.fixes_applied') })
  })

  test('a rejected pcFix does not stop the others and is reported with Rust’s message', async () => {
    const { store, pcFix, notify, pcChecks } = await setup({
      checks,
      pcFix: (_config, id) =>
        id === 'pagefile' ? Promise.reject(new BackendError('pc_fix', 'needs admin')) : Promise.resolve('done'),
    })
    await store.refresh()
    await store.fixAll()
    expect(pcFix.mock.calls.map((c) => c[1])).toEqual(['pagefile', 'nv_cache'])
    expect(pcChecks).toHaveBeenCalledTimes(2)
    expect(store.results['pagefile']).toEqual({ text: 'needs admin', failed: true })
    expect(store.results['nv_cache']).toEqual({ text: 'done', failed: false })
    expect(notify).toHaveBeenCalledTimes(1)
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('setup.notice.fixes_failed'),
      body: 'Title pagefile: needs admin',
    })
  })

  test('a fix that wants a restart but failed does not ask for one', async () => {
    const { store, notify } = await setup({
      checks: [check('pagefile', { status: 'warn', fix: 'x', reboot: true })],
      pcFix: () => Promise.reject(new Error('no')),
    })
    await store.refresh()
    await store.fixAll()
    expect(notify.mock.calls[0]?.[0].title).toBe(t('setup.notice.fixes_failed'))
  })

  test('the preset fix sets the console and texture from the video memory, without calling pcFix', async () => {
    const { store, pcFix, settings, settingsCommands } = await setup({
      checks: [check('preset', { status: 'warn', fix: 'Apply' })],
      hardware: { ...HARDWARE, vramBytes: 6 * 2 ** 30 },
    })
    await store.refresh()
    await store.fixAll()
    expect(pcFix).not.toHaveBeenCalled()
    expect(settings.config.launch.console).toBe('series-s')
    expect(settings.values.texture_detail).toBe('2 levels down')
    expect(settingsCommands.saveSettings).toHaveBeenCalledWith('C:/data', { texture_detail: '2 levels down' })
  })

  test('the preset fix on a 24 GB card left on Series S sets Series X and leaves the textures', async () => {
    const { store, pcFix, settings, settingsCommands } = await setup({
      checks: [check('preset', { status: 'warn', fix: 'Apply recommended' })],
      hardware: { ...HARDWARE, vramBytes: 24 * 2 ** 30 },
    })
    settings.setLaunch('console', 'series-s')
    await store.refresh()
    expect(store.checks[0]?.fix).toBe('Apply recommended')
    await store.fixAll()
    expect(pcFix).not.toHaveBeenCalled()
    expect(settings.config.launch.console).toBe('series-x')
    expect(settingsCommands.saveSettings).not.toHaveBeenCalled()
  })
})

describe('the driver for an ASRock BC-250 (Linux)', () => {
  const OFFERED = check('bc250', { status: 'bad', fix: 'Install the driver' })
  const OURS = check('bc250_own', { fix: 'Remove the driver' })

  beforeEach(() => localStorage.clear())

  test('nobody is asked but the owner of that board, and not while its driver is fine', async () => {
    const others = [check('gpu', { status: 'bad', fix: 'x' }), check('d3dcompiler', { status: 'warn', fix: 'x' })]
    for (const checks of [[], others, [check('bc250')], [OURS]]) {
      const { store } = await setup({ checks })
      expect(store.asksDriver).toBe(false)
      await store.refresh()
      expect(store.asksDriver).toBe(false)
    }
  })

  test('a no installs nothing and is remembered, and the button asks again', async () => {
    const first = await setup({ checks: [OFFERED] })
    await first.store.refresh()
    expect(first.store.asksDriver).toBe(true)
    await first.store.answerDriver(false)
    expect(first.store.asksDriver).toBe(false)
    expect(first.pcFix).not.toHaveBeenCalled()
    expect(first.notify).not.toHaveBeenCalled()

    const later = await setup({ checks: [OFFERED] })
    await later.store.refresh()
    expect([later.store.asksDriver, later.store.driverAskedFor]).toEqual([false, false])
    later.store.askDriver()
    expect([later.store.asksDriver, later.store.driverAskedFor]).toEqual([false, true])
    await later.store.answerDriver(false)
    expect(later.store.driverAskedFor).toBe(false)
  })

  test('a yes installs it, asks nothing meanwhile, and says so wherever the player is', async () => {
    let finish: (text: string) => void = () => {}
    let checks = [OFFERED]
    const { store, pcFix, notify } = await setup({
      pcChecks: () => Promise.resolve(checks),
      pcFix: () => new Promise((resolve) => (finish = resolve)),
    })
    await store.refresh()
    const answering = store.answerDriver(true)
    await vi.waitFor(() => expect(pcFix).toHaveBeenCalledTimes(1))
    expect(pcFix.mock.calls[0]?.[1]).toBe('bc250')
    store.askDriver()
    expect([store.asksDriver, store.driverAskedFor]).toEqual([false, false])
    checks = [OURS]
    finish('in English')
    await answering
    expect(notify.mock.calls).toEqual([[{ tone: 'info', title: t('driver.installed') }]])
    // Not kept for its row, which would still say it once the driver is taken away.
    expect(store.results).toEqual({})
    expect(store.asksDriver).toBe(false)
  })

  test('an install that fails is said with its reason, and is asked about again at the next start alone', async () => {
    const { store, notify } = await setup({
      checks: [OFFERED],
      pcFix: () => Promise.reject(new BackendError('pc_fix', 'no network')),
    })
    await store.refresh()
    await store.answerDriver(true)
    expect(notify.mock.calls).toEqual([[{ tone: 'error', title: t('driver.failed'), body: 'no network' }]])
    expect(store.results['bc250']).toEqual({ text: 'no network', failed: true })
    expect(store.asksDriver).toBe(false)
    const next = await setup({ checks: [OFFERED] })
    await next.store.refresh()
    expect(next.store.asksDriver).toBe(true)
    await next.store.answerDriver(true)
    const after = await setup({ checks: [OFFERED] })
    await after.store.refresh()
    expect(after.store.asksDriver).toBe(false)
  })

  test.each([
    ['[unreachable] at git.example: [unreachable] nobody answers', 'driver.unreachable'],
    ['[game-running] Close the game first', 'driver.game_running'],
    ['[disk-full] No space left on device', 'update.error.disk_full'],
  ] as const)('the code of a refusal is put in words: %s', async (message, id) => {
    const { store, notify } = await setup({
      checks: [OFFERED],
      pcFix: () => Promise.reject(new BackendError('pc_fix', message)),
    })
    await store.refresh()
    await store.answerDriver(true)
    expect(notify.mock.calls[0]?.[0].body).toBe(t(id))
    expect(store.results['bc250']?.text).toBe(t(id))
  })

  test('its removal is said too: the row it was asked from is gone by then', async () => {
    let checks = [OURS]
    const { store, pcFix, notify } = await setup({ pcChecks: () => Promise.resolve(checks) })
    await store.refresh()
    checks = [OFFERED]
    await store.fix('bc250_own')
    expect(pcFix.mock.calls.map((c) => c[1])).toEqual(['bc250_own'])
    expect(notify.mock.calls).toEqual([[{ tone: 'info', title: t('driver.removed') }]])
  })

  test('"Fix all" neither installs nor removes it', async () => {
    const { store, pcFix } = await setup({ checks: [OFFERED, OURS, check('swap', { status: 'warn', fix: 'x' })] })
    await store.refresh()
    await store.fixAll()
    expect(pcFix.mock.calls.map((c) => c[1])).toEqual(['swap'])
  })

  test('it is a download: its progress is told and Stop ends it without a word', async () => {
    let end: (error: Error) => void = () => {}
    const { store, progress, notify } = await setup({
      checks: [OFFERED],
      pcFix: () => new Promise((_, reject) => (end = reject)),
      cancelPcFix: () => {
        end(new BackendError('pc_fix', 'Operation canceled'))
        return Promise.resolve()
      },
    })
    await store.refresh()
    const answering = store.answerDriver(true)
    await vi.waitFor(() => expect(progress.size).toBe(1))
    for (const h of progress) h({ id: 'bc250', message: 'Downloading', bytes: 1, total: 4 })
    expect(store.fixProgress?.bytes).toBe(1)
    await store.stopFix()
    await answering
    expect(notify).not.toHaveBeenCalled()
  })
})

describe('recommendedPreset', () => {
  // Same table as pcsetup::recommended_preset (Rust): keep the two in step.
  test.each([
    [5.9, { console: 'series-s', texture: '2 levels down' }],
    [8, { console: 'series-s', texture: 'default' }],
    [10, { console: 'series-s', texture: 'default' }],
    [11, { console: 'series-x', texture: 'default' }],
    [12, { console: 'series-x', texture: 'default' }],
    [16, { console: 'series-x', texture: 'default' }],
    [24, { console: 'series-x', texture: 'default' }],
    [32, { console: 'series-x', texture: 'default' }],
  ])('%s GB', (gb, preset) => {
    expect(recommendedPreset({ ...HARDWARE, vramBytes: gb * 2 ** 30 })).toEqual(preset)
  })

  test('unknown video memory: no recommendation', () => {
    expect(recommendedPreset({ ...HARDWARE, vramBytes: null })).toBeNull()
    expect(recommendedPreset(null)).toBeNull()
  })
})

describe('SetupStore.fix', () => {
  test('returns Rust’s text, records it, and rechecks', async () => {
    const { store, pcChecks, pcFix, settings } = await setup()
    const text = await store.fix('heap')
    expect(text).toBe('fixed heap')
    expect(pcFix).toHaveBeenCalledWith(settings.config, 'heap')
    expect(store.results['heap']).toEqual({ text: 'fixed heap', failed: false })
    expect(pcChecks).toHaveBeenCalledTimes(1)
  })

  test('a rejection comes back as the message and is marked failed', async () => {
    const { store } = await setup({ pcFix: () => Promise.reject(new BackendError('pc_fix', 'denied')) })
    expect(await store.fix('heap')).toBe('denied')
    expect(store.results['heap']).toEqual({ text: 'denied', failed: true })
    expect(store.busy).toBeNull()
  })

  test('the gpu and driver checks open their pages instead of calling pcFix', async () => {
    const { store, openLink, pcFix } = await setup()
    await store.fix('gpu')
    await store.fix('driver')
    expect(openLink.mock.calls).toEqual([['mandy-releases'], ['nvidia-driver']])
    expect(pcFix).not.toHaveBeenCalled()
  })

  test('recheck forgets the results first', async () => {
    const { store } = await setup()
    await store.fix('heap')
    await store.recheck()
    expect(store.results).toEqual({})
  })
})

describe('SetupStore info and logs', () => {
  test('copyInfo writes what the backend returns to the clipboard, then raises an info notice', async () => {
    const { store, copyInfo, notify, settings } = await setup()
    store.diagnostic = true
    await store.copyInfo()
    expect(copyInfo).toHaveBeenCalledWith(settings.config, true)
    expect(writeText).toHaveBeenCalledWith('INFO TEXT')
    expect(notify).toHaveBeenCalledWith({ tone: 'info', title: t('setup.notice.copied') })
  })

  test('a clipboard failure raises an error notice with its message', async () => {
    writeText.mockRejectedValue(new Error('clipboard denied'))
    const { store, notify } = await setup()
    await store.copyInfo()
    expect(notify).toHaveBeenCalledWith({
      tone: 'error',
      title: t('setup.notice.copy_failed'),
      body: 'clipboard denied',
    })
  })

  test('a copy_info failure raises an error notice with Rust’s message and does not touch the clipboard', async () => {
    const { store, copyInfo, notify } = await setup()
    copyInfo.mockRejectedValue(new BackendError('copy_info', 'no leonida.exe'))
    await store.copyInfo()
    expect(writeText).not.toHaveBeenCalled()
    expect(notify).toHaveBeenCalledWith({ tone: 'error', title: t('setup.notice.copy_failed'), body: 'no leonida.exe' })
  })

  test('saveLogs waits for the settings to be written, passes the diagnostic flag and returns the result', async () => {
    const { store, saveLogs, notify, settings } = await setup()
    const flush = vi.spyOn(settings, 'flush')
    store.diagnostic = true
    const saved = await store.saveLogs()
    expect(flush).toHaveBeenCalled()
    expect(flush.mock.invocationCallOrder[0]).toBeLessThan(saveLogs.mock.invocationCallOrder[0] ?? 0)
    expect(saveLogs).toHaveBeenCalledWith(settings.config, true)
    expect(saved.path).toBe('C:\\logs\\mandy-logs.zip')
    // "Check it before sharing: <file>" asks the player to look at the zip: a warning, which stays until closed.
    expect(notify).toHaveBeenCalledWith({
      tone: 'warn',
      title: t('setup.notice.logs_saved', { file: 'mandy-logs.zip' }),
    })
  })

  test('a zip warning is a warn notice naming the reason', async () => {
    const { store, saveLogs, notify } = await setup()
    saveLogs.mockResolvedValue({ path: 'C:\\logs\\launcher.zip', warning: 'exe too old' })
    await store.saveLogs()
    expect(notify).toHaveBeenCalledWith({
      tone: 'warn',
      title: t('setup.notice.logs_no_zip', { why: 'exe too old', file: 'launcher.zip' }),
    })
  })

  test('a saveLogs failure raises an error notice and rejects with the message', async () => {
    const { store, saveLogs, notify } = await setup()
    saveLogs.mockRejectedValue(new BackendError('save_logs', 'disk full'))
    await expect(store.saveLogs()).rejects.toThrow('disk full')
    expect(notify).toHaveBeenCalledWith({ tone: 'error', title: t('setup.notice.logs_failed'), body: 'disk full' })
  })

  test('openLogs raises an error notice when the backend refuses', async () => {
    const { store, openLogs, notify } = await setup()
    await store.openLogs()
    expect(openLogs).toHaveBeenCalled()
    expect(notify).not.toHaveBeenCalled()
    openLogs.mockRejectedValue(new BackendError('open_logs', 'no folder'))
    await store.openLogs()
    expect(notify).toHaveBeenCalledWith({ tone: 'error', title: t('setup.notice.open_logs_failed'), body: 'no folder' })
  })
})
