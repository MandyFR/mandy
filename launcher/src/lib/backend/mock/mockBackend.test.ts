import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type { ProcessStatus } from '../types'
import { SCENARIO_NAMES, scenarios } from './scenarios'
import { createMockBackend, gpuFromSearch } from './mockBackend'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

describe('mock backend', () => {
  test('first-start: bootstrap resolves, prepare is not_prepared', async () => {
    const backend = createMockBackend('first-start')
    const boot = await backend.commands.bootstrap()
    expect(boot.appVersion).toBeTruthy()
    expect(boot.definitions.length).toBeGreaterThan(0)
    await expect(backend.commands.prepareStatus(boot.config)).resolves.toEqual({ state: 'not_prepared' })
  })

  test('first-start: startProcess plays the scenario statuses to listeners in order', async () => {
    const backend = createMockBackend('first-start')
    const boot = await backend.commands.bootstrap()
    const seen: ProcessStatus[] = []
    await backend.events.onProcessStatus((s) => seen.push(s))
    await backend.commands.startProcess(boot.config, 'play', false)
    await vi.runAllTimersAsync()
    const script = scenarios['first-start'].statusScript.map((step) => step.status)
    expect(script.length).toBeGreaterThan(2)
    expect(seen).toEqual(script)
  })

  test('an unlistened listener gets nothing more', async () => {
    const backend = createMockBackend('first-start')
    const boot = await backend.commands.bootstrap()
    const seen: ProcessStatus[] = []
    const off = await backend.events.onProcessStatus((s) => seen.push(s))
    off()
    await backend.commands.startProcess(boot.config, 'play', false)
    await vi.runAllTimersAsync()
    expect(seen).toEqual([])
  })

  test('stopProcess ends the run with a stopping then an inactive status', async () => {
    const backend = createMockBackend('playing')
    const seen: ProcessStatus[] = []
    await backend.events.onProcessStatus((s) => seen.push(s))
    await vi.runAllTimersAsync()
    expect(seen.at(-1)).toMatchObject({
      kind: 'play',
      active: true,
      message: expect.stringMatching(/^@note pipelines: the list was made before/),
    })
    await backend.commands.stopProcess()
    await vi.runAllTimersAsync()
    expect(seen.at(-1)?.active).toBe(false)
    expect(seen.at(-1)?.failed).toBe(false)
  })

  test('Compile only (a shaders run) ends with an inactive status, so the run returns to ready', async () => {
    const backend = createMockBackend('first-start')
    const boot = await backend.commands.bootstrap()
    const seen: ProcessStatus[] = []
    await backend.events.onProcessStatus((s) => seen.push(s))
    await backend.commands.startProcess(boot.config, 'shaders', false)
    await vi.runAllTimersAsync()
    expect(seen.every((s) => s.kind === 'shaders')).toBe(true)
    expect(seen.at(-1)).toMatchObject({ active: false, failed: false })
  })

  test('stopping: after STOP the run stays in Stopping for a few seconds', async () => {
    const backend = createMockBackend('stopping')
    const seen: ProcessStatus[] = []
    await backend.events.onProcessStatus((s) => seen.push(s))
    await vi.runAllTimersAsync()
    await backend.commands.stopProcess()
    await vi.advanceTimersByTimeAsync(2500)
    expect(seen.at(-1)?.active).toBe(true)
    await vi.runAllTimersAsync()
    expect(seen.at(-1)?.active).toBe(false)
  })

  test('may-compile: the launcher cannot tell (prepare_status answers unknown) on a set-up install', async () => {
    const backend = createMockBackend('may-compile')
    const boot = await backend.commands.bootstrap()
    await expect(backend.commands.prepareStatus(boot.config)).resolves.toEqual({ state: 'unknown' })
    expect(boot.config.paths.leonidaExe).not.toBe('')
  })

  test('failed ends on a failed status with a reason', async () => {
    const backend = createMockBackend('failed')
    const seen: ProcessStatus[] = []
    await backend.events.onProcessStatus((s) => seen.push(s))
    await vi.runAllTimersAsync()
    expect(seen.at(-1)).toMatchObject({ failed: true, active: false, reason: 'device_lost' })
  })

  test.each(SCENARIO_NAMES)('%s: every command a screen needs resolves', async (name) => {
    const backend = createMockBackend(name)
    const boot = await backend.commands.bootstrap()
    const c = boot.config
    const update = backend.commands.checkUpdate()
    if (name === 'sites-silent') await expect(update).rejects.toMatch(/^\[unreachable\] at /)
    else await expect(update).resolves.toMatchObject({ updateAvailable: expect.any(Boolean) })
    await expect(backend.commands.prepareStatus(c)).resolves.toEqual({ state: scenarios[name].prepareState })
    await expect(backend.commands.pcChecks(c, 'Console', 'High')).resolves.toBeInstanceOf(Array)
    await expect(backend.commands.hardwareInfo()).resolves.toMatchObject({ logicalCores: expect.any(Number) })
    await expect(backend.commands.launcherStats()).resolves.toBeTypeOf('object')
    await expect(backend.commands.runtimeStatus(c.paths.leonidaExe)).resolves.toBeInstanceOf(Array)
    await expect(backend.commands.fgTools(c)).resolves.toSatisfy((v: unknown) => v === null || typeof v === 'object')
    await expect(backend.commands.loadSettings(c.paths.dataDir)).resolves.toBeTypeOf('object')
    await expect(backend.commands.openLogs()).resolves.toBeUndefined()
    await expect(backend.dialogs.pickFolder()).resolves.toSatisfy((v: unknown) => v === null || typeof v === 'string')
    await expect(backend.window.isMaximized()).resolves.toBe(false)
  })

  test('the mock window has the page’s focus: asked, then followed through the page’s focus and blur', async () => {
    const { window: win, commands } = createMockBackend('ready')
    const hasFocus = vi.spyOn(document, 'hasFocus').mockReturnValue(false)
    try {
      await expect(win.isFocused()).resolves.toBe(false)
      await expect(commands.windowIsForeground()).resolves.toBe(false)
      const seen: boolean[] = []
      const off = await win.onFocusChanged((focused) => seen.push(focused))
      globalThis.dispatchEvent(new Event('blur'))
      globalThis.dispatchEvent(new Event('focus'))
      off()
      globalThis.dispatchEvent(new Event('blur'))
      expect(seen).toEqual([false, true])
    } finally {
      hasFocus.mockRestore()
    }
  })

  test('scenarios cover the 12 play screens, the four screen scenarios, SETTINGS by card, what the launcher says by itself, the reports and the refused starts', () => {
    expect([...SCENARIO_NAMES].sort()).toEqual(
      [
        'first-run',
        'first-steps',
        'first-steps-nothing',
        'first-steps-refused',
        'saves-elsewhere',
        'update-ready',
        'ready',
        'first-start',
        'new-driver',
        'may-compile',
        'compiling-shaders',
        'compiling-pipelines',
        'starting',
        'playing',
        'stopping',
        'failed',
        'card-hung',
        'card-compiler',
        'card-driver',
        'card-refused',
        'none-generated',
        'files-missing',
        'no-game',
        'sites-silent',
        'zip-unknown',
        'zip-another',
        'disk-low',
        'memory-short',
        'memory-restart',
        'memory-drive',
        'mac-hungry',
        'mac-small',
        'mac-no-metal',
        'dll-gone',
        'setup-problems',
        'setup-full',
        'one-channel',
        'settings-loaded',
        'console-busy',
        'runtime-missing',
        'card-8gb',
        'card-12gb',
        'card-unknown',
        'memory-over',
        'memory-brief',
        'memory-changed',
        'message',
        'news',
        'message-and-news',
        'report-many',
        'report-offline',
        'my-reports',
        'reports-blocked',
        // The native engine.
        'native-left-out',
        'native-gone',
        'native-held',
        'native-offered',
        'native-first',
        'native-shaders',
        'native-ready',
        'native-unused',
        'native-crashed',
        'native-no-room',
      ].sort(),
    )
  })

  test.each(SCENARIO_NAMES)('%s: a runtime package is missing only in runtime-missing', async (name) => {
    const backend = createMockBackend(name)
    const exe = (await backend.commands.bootstrap()).config.paths.leonidaExe
    const missing = (await backend.commands.runtimeStatus(exe)).filter((p) => p.status === 'Missing')
    expect(missing.length > 0).toBe(name === 'runtime-missing')
  })

  test('installing or importing a runtime package leaves it verified (Installed means files that do not match)', async () => {
    const backend = createMockBackend('runtime-missing')
    const exe = (await backend.commands.bootstrap()).config.paths.leonidaExe
    const [missing] = (await backend.commands.runtimeStatus(exe)).filter((p) => p.status === 'Missing')
    expect(missing).toBeDefined()
    const installed = await backend.commands.installRuntimes(exe, missing!.id)
    expect(installed.find((p) => p.id === missing!.id)?.status).toBe('Verified')

    const other = createMockBackend('runtime-missing')
    const imported = await other.commands.importRuntime(exe, missing!.id, ['C:\\Example\\sample.dll'])
    expect(imported.find((p) => p.id === missing!.id)?.status).toBe('Verified')
  })

  test('update-ready offers an update, ready does not', async () => {
    await expect(createMockBackend('update-ready').commands.checkUpdate()).resolves.toMatchObject({
      updateAvailable: true,
    })
    await expect(createMockBackend('ready').commands.checkUpdate()).resolves.toMatchObject({ updateAvailable: false })
  })

  test('installUpdate’s sample progress uses the stage names updater.rs sends', async () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'updater.rs'), 'utf8')
    // emit_progress(app, "stage", …) and the download's own progress("stage", …), which emit_progress sends.
    const stages = [...rust.matchAll(/(?:emit_progress\(\s*app,|\bprogress\()\s*"([a-z]+)"/g)].map((m) => m[1])
    expect(stages).toContain('downloading')
    const backend = createMockBackend('update-ready')
    const seen: string[] = []
    await backend.events.onUpdateProgress((p) => seen.push(p.stage))
    await backend.commands.installUpdate('C:/Example/leonida.exe')
    expect(seen.length).toBeGreaterThan(0)
    for (const stage of seen) expect(stages).toContain(stage)
  })

  test('mock data holds no game paths or http(s) urls', () => {
    // The sample message's button is Mandy's own Discord, the kind of page it may open.
    const text = JSON.stringify(scenarios).replaceAll('https://discord.gg/GrandTheftPC', '')
    expect(text).not.toMatch(/https?:\/\//)
    expect(text).not.toMatch(/Users[\\/]|GTA|Documents/i)
  })

  test('gpuFromSearch: absent or empty gives null', () => {
    expect(gpuFromSearch('')).toBeNull()
    expect(gpuFromSearch('?scenario=ready')).toBeNull()
    expect(gpuFromSearch('?gpu=')).toBeNull()
    expect(gpuFromSearch('?gpu=%20%20')).toBeNull()
  })

  test('gpuFromSearch: aliases are case-insensitive and give the full card name', () => {
    expect(gpuFromSearch('?gpu=rtx3090')).toBe('NVIDIA GeForce RTX 3090')
    expect(gpuFromSearch('?gpu=RTX2080')).toBe('NVIDIA GeForce RTX 2080')
    expect(gpuFromSearch('?scenario=ready&gpu=Rtx4070')).toBe('NVIDIA GeForce RTX 4070')
    expect(gpuFromSearch('?gpu=rx7900')).toBe('AMD Radeon RX 7900 XTX')
  })

  test('gpuFromSearch: a raw name is URL-decoded and used as is', () => {
    expect(gpuFromSearch('?scenario=ready&gpu=NVIDIA%20GeForce%20RTX%203090')).toBe('NVIDIA GeForce RTX 3090')
    expect(gpuFromSearch('?gpu=Intel+Arc+A770')).toBe('Intel Arc A770')
  })

  test('gpuFromSearch: a name that is an Object prototype key is a raw name, not a lookup', () => {
    expect(gpuFromSearch('?gpu=constructor')).toBe('constructor')
    expect(gpuFromSearch('?gpu=toString')).toBe('toString')
    expect(gpuFromSearch('?gpu=__proto__')).toBe('__proto__')
  })

  test('without a gpu option the hardware stays the sample card', async () => {
    const backend = createMockBackend('ready')
    await expect(backend.commands.hardwareInfo()).resolves.toMatchObject({ gpu: 'Sample GPU 12 GB' })
    await expect(backend.commands.launcherStats()).resolves.toMatchObject({
      preparedFor: { gpu: 'Sample GPU 12 GB' },
    })
  })

  test('a gpu option replaces hardware.gpu and the prepared-for card, keeping the scenario prepare state', async () => {
    const backend = createMockBackend('ready', { gpu: 'NVIDIA GeForce RTX 3090' })
    const boot = await backend.commands.bootstrap()
    await expect(backend.commands.hardwareInfo()).resolves.toMatchObject({
      gpu: 'NVIDIA GeForce RTX 3090',
      driver: '999.99',
    })
    const stats = await backend.commands.launcherStats()
    expect(stats.preparedFor).toMatchObject({ gpu: 'NVIDIA GeForce RTX 3090', driver: '999.99' })
    await expect(backend.commands.prepareStatus(boot.config)).resolves.toEqual({
      state: scenarios.ready.prepareState,
    })
  })

  test('a gpu option leaves a scenario with no prepared state without one', async () => {
    const backend = createMockBackend('first-start', { gpu: 'NVIDIA GeForce RTX 3090' })
    await expect(backend.commands.launcherStats()).resolves.toMatchObject({ preparedFor: null })
  })

  test('a gpu option does not touch the shared scenario data', async () => {
    createMockBackend('ready', { gpu: 'NVIDIA GeForce RTX 3090' })
    expect(scenarios.ready.hardware.gpu).toBe('Sample GPU 12 GB')
  })
})
