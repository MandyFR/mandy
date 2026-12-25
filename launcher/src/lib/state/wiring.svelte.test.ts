import { flushSync } from 'svelte'
import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Hardware, Package, PrepareState, PreparedFor } from '../backend/types'
import { processStatus, testBackend } from './fixtures/testBackend'
import { createStores, type Stores } from './stores'
import { bootStores, connectStores, watchPaths } from './wiring.svelte'

const made: Stores[] = []
const offs: (() => void)[] = []

async function setup(options: Parameters<typeof testBackend>[0] = {}) {
  const t = testBackend(options)
  const boot = await t.backend.commands.bootstrap()
  const stores = createStores(t.backend, boot)
  made.push(stores)
  return { ...t, boot, stores }
}

afterEach(() => {
  localStorage.clear()
  for (const off of offs.splice(0)) off()
  for (const s of made.splice(0)) s.dispose()
})

const line = (text: string, source = 'stdout') => ({ source, text })

const pkg = (id: string, status: Package['status'] = 'Verified'): Package => ({
  id,
  title: id,
  detail: '',
  folder: id,
  status,
  missing: [],
  mismatched: [],
})

/** Runtime commands over one list per leonida.exe: an install verifies the package it is asked for. */
function runtimeBackend(lists: Record<string, Package[]>) {
  return {
    runtimeStatus: (exe: string) => Promise.resolve(lists[exe] ?? []),
    installRuntimes: (exe: string, id: string | null) => {
      lists[exe] = (lists[exe] ?? []).map((p) => (p.id === id ? { ...p, status: 'Verified' as const } : p))
      return Promise.resolve(lists[exe] ?? [])
    },
  }
}
const EXE = 'C:\\Example\\Leonida\\leonida.exe'
const count = (calls: Record<string, unknown[][]>, name: string) => calls[name]?.length ?? 0

describe('connectStores', () => {
  test('process-log lines go to the console, categorised by the kind of the last status', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'shaders', message: 'Starting shaders' }))
    emit.log([line('translated one')])
    expect(stores.console.lines.map((l) => [l.text, l.category])).toEqual([['translated one', 'shaders']])
  })

  test('a profile run’s lines are labelled with the profile run, not with the run before it', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'shaders', message: 'Starting shaders' }))
    emit.status(processStatus({ kind: 'shaders', active: false }))
    emit.status(processStatus({ kind: 'profile', message: 'Applying the NVIDIA profile' }))
    emit.log([line('Profile written')])
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    emit.log([line('Starting the title')])
    expect(stores.console.lines.map((l) => [l.text, l.category])).toEqual([
      ['Profile written', 'game'],
      ['Starting the title', 'game'],
    ])
  })

  test('launcher-stats events replace the stats', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.stats({ preparedFor: null, known: 12 })
    expect(stores.stats.current).toEqual({ preparedFor: null, known: 12 })
  })

  describe('a launcher-stats event that changes the pipelines record reads the pipelines state again', () => {
    const made: PreparedFor = {
      exeSha256: 'a'.repeat(64),
      gpu: 'Sample GPU 12 GB',
      driver: '999.99',
      cacheDir: 'C:\\Example\\Cache',
      direct3d: '1.620.2.0',
    }

    async function connected() {
      let state: PrepareState = 'not_prepared'
      const t = await setup({ scenario: 'first-start', commands: { prepareStatus: () => Promise.resolve({ state }) } })
      offs.push(await connectStores(t.stores, t.backend))
      await t.stores.prepare.refresh()
      return { ...t, asked: count(t.calls, 'prepareStatus'), answer: (next: PrepareState) => (state = next) }
    }

    test('"The pipeline list is made" mid-run: the record comes, PLAY and PC SETUP know at once', async () => {
      const { stores, emit, calls, asked, answer } = await connected()
      expect(stores.prepare.state).toBe('not_prepared')
      answer('prepared')
      emit.stats({ preparedFor: made, known: 1 })
      await vi.waitFor(() => expect(stores.prepare.state).toBe('prepared'))
      expect(count(calls, 'prepareStatus')).toBe(asked + 1)
    })

    test('the same record again (another stats write) reads nothing', async () => {
      const { emit, calls, asked } = await connected()
      emit.stats({ preparedFor: made, known: 1 })
      emit.stats({ preparedFor: { ...made }, known: 2 })
      emit.stats({ preparedFor: { ...made }, ready: 3 })
      await Promise.resolve()
      expect(count(calls, 'prepareStatus')).toBe(asked + 1)
    })

    test.each<[string, Partial<PreparedFor>]>([
      ['leonida.exe', { exeSha256: 'b'.repeat(64) }],
      ['card', { gpu: 'Other GPU' }],
      ['driver', { driver: '999.98' }],
      ['cache folder', { cacheDir: 'C:\\Example\\Other' }],
      ['Direct3D', { direct3d: '10.0.26100.10068' }],
    ])('a record for another %s reads it again', async (_what, change) => {
      const { emit, calls, asked } = await connected()
      emit.stats({ preparedFor: made })
      emit.stats({ preparedFor: { ...made, ...change } })
      await Promise.resolve()
      expect(count(calls, 'prepareStatus')).toBe(asked + 2)
    })

    test('no record before and none now reads nothing', async () => {
      const { emit, calls, asked } = await connected()
      emit.stats({ preparedFor: null, known: 12 })
      await Promise.resolve()
      expect(count(calls, 'prepareStatus')).toBe(asked)
    })
  })

  test('profile runs count as an active process', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'profile', active: true }))
    expect(stores.profileActive.current).toBe(true)
    emit.status(processStatus({ kind: 'profile', active: false }))
    expect(stores.profileActive.current).toBe(false)
  })

  test('a profile run that ends says how in a notice, an error when it failed (legacy setNotice at the end of a run)', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'profile', message: 'Starting profile' }))
    expect(stores.notices.items).toEqual([])
    emit.status(
      processStatus({
        kind: 'profile',
        active: false,
        failed: true,
        message: 'NVIDIA shader profile requires administrator rights',
      }),
    )
    expect(stores.notices.items).toMatchObject([
      { tone: 'error', title: 'NVIDIA shader profile requires administrator rights' },
    ])
    emit.status(processStatus({ kind: 'profile', message: 'Starting profile' }))
    emit.status(processStatus({ kind: 'profile', active: false, message: 'NVIDIA shader profile needs no changes' }))
    expect(stores.notices.items).toHaveLength(2)
    expect(stores.notices.items[1]).toMatchObject({ tone: 'info', title: 'NVIDIA shader profile needs no changes' })
  })

  test('the end of a play run raises no such notice: the PLAY page shows it', async () => {
    const { stores, backend, emit } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    emit.status(processStatus({ kind: 'play', active: false, message: 'Game stopped' }))
    expect(stores.notices.items).toEqual([])
  })

  test('a run that ends refreshes the pipelines status, the stats and the PC checks', async () => {
    const { stores, backend, emit, calls } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    const before = [count(calls, 'prepareStatus'), count(calls, 'launcherStats'), count(calls, 'pcChecks')]
    emit.status(processStatus({ kind: 'play', active: false, message: 'Stopped' }))
    await Promise.resolve()
    expect(stores.run.state.kind).toBe('ready')
    expect([count(calls, 'prepareStatus'), count(calls, 'launcherStats'), count(calls, 'pcChecks')]).toEqual(
      before.map((n) => n + 1),
    )
  })

  test('a run that ends does not read the recommend card again (it starts leonida.exe; beta only redraws the card)', async () => {
    const { stores, backend, emit, calls } = await setup()
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    const before = calls.recommend?.length ?? 0
    emit.status(processStatus({ kind: 'play', active: false, message: 'Stopped' }))
    await Promise.resolve()
    await Promise.resolve()
    expect(calls.recommend?.slice(before) ?? []).toEqual([])
  })

  test('a game that ends has settings.ini read again: the in-game menu may have changed it (legacy refreshSettings)', async () => {
    let file: Record<string, string> = { upscaler: 'dlss' }
    const { stores, backend, emit, calls } = await setup({
      commands: { loadSettings: () => Promise.resolve({ ...file }) },
    })
    offs.push(await connectStores(stores, backend))
    await stores.settings.loadValues()
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    file = { upscaler: 'fsr' }
    const before = count(calls, 'loadSettings')
    emit.status(processStatus({ kind: 'play', active: false, message: 'Game stopped' }))
    await vi.waitFor(() => expect(stores.settings.values).toEqual({ upscaler: 'fsr' }))
    expect(count(calls, 'loadSettings')).toBe(before + 1)
  })

  test('the returned function removes every listener', async () => {
    const { stores, backend, listeners } = await setup()
    const off = await connectStores(stores, backend)
    expect(listeners().status).toBeGreaterThan(0)
    expect(listeners().log).toBeGreaterThan(0)
    off()
    expect(listeners()).toMatchObject({ status: 0, log: 0, stats: 0 })
  })
})

describe('run errors as notices', () => {
  async function refusedStop(stores: Stores, emit: Awaited<ReturnType<typeof setup>>['emit']) {
    emit.status(processStatus({ message: 'Starting Play' }))
    await stores.run.stop()
    await vi.waitFor(() => expect(stores.run.error).not.toBeNull())
    flushSync()
  }
  const refusing = { stopProcess: () => Promise.reject('Windows refused (sample).') }

  test('a refused stop raises one error notice with its reason', async () => {
    const { stores, backend, emit } = await setup({ commands: refusing })
    offs.push(await connectStores(stores, backend))
    await refusedStop(stores, emit)
    expect(stores.notices.items).toHaveLength(1)
    expect(stores.notices.items[0]).toMatchObject({
      tone: 'error',
      title: 'The last request was refused',
      body: 'Windows refused (sample).',
    })
  })

  test('dismissing the notice clears run.error, and no second notice comes', async () => {
    const { stores, backend, emit } = await setup({ commands: refusing })
    offs.push(await connectStores(stores, backend))
    await refusedStop(stores, emit)
    stores.notices.dismiss(stores.notices.items[0]!.id)
    flushSync()
    expect(stores.run.error).toBeNull()
    expect(stores.notices.items).toHaveLength(0)
  })

  test('the notice goes when the error clears by itself (the next stop, play or a status)', async () => {
    const { stores, backend, emit } = await setup({ commands: refusing })
    offs.push(await connectStores(stores, backend))
    await refusedStop(stores, emit)
    emit.status(processStatus({ active: false, message: '' }))
    flushSync()
    expect(stores.run.error).toBeNull()
    expect(stores.notices.items).toHaveLength(0)
  })

  test('the same refusal again after it was dismissed raises a new notice', async () => {
    const { stores, backend, emit } = await setup({ commands: refusing })
    offs.push(await connectStores(stores, backend))
    await refusedStop(stores, emit)
    stores.notices.dismiss(stores.notices.items[0]!.id)
    flushSync()
    await stores.run.stop()
    await vi.waitFor(() => expect(stores.run.error).not.toBeNull())
    flushSync()
    expect(stores.notices.items).toHaveLength(1)
  })
})

describe('bootStores', () => {
  test('the first refreshes run, and the MFG default is applied once the hardware is known', async () => {
    const { stores, calls } = await setup({
      commands: {
        hardwareInfo: () =>
          Promise.resolve({ gpu: 'NVIDIA GeForce RTX 3090', vramBytes: 2 ** 34, logicalCores: 8, os: 'W' }),
      },
    })
    await bootStores(stores)
    // Boot waits for the pipelines status and the game's settings only; the rest is started and arrives on its own.
    await vi.waitFor(() => {
      for (const name of ['prepareStatus', 'pcChecks', 'launcherStats', 'fgTools', 'hardwareInfo', 'loadSettings']) {
        expect(count(calls, name), name).toBe(1)
      }
      // The game's recommendation is not shown (gameRecommendation.ts): leonida.exe is not asked for it.
      expect(count(calls, 'recommend')).toBe(0)
      expect(stores.settings.config.launch.useMfgUnlocker).toBe(true)
    })
    expect(stores.hardware.current?.gpu).toBe('NVIDIA GeForce RTX 3090')
    expect(stores.stats.current).not.toBeNull()
    expect(count(calls, 'saveConfig')).toBe(1)
  })

  test('boot waits for the pipelines status and the settings values, and for nothing slower', async () => {
    const never = () => new Promise<never>(() => {})
    const { stores } = await setup({
      commands: {
        pcChecks: never,
        launcherStats: never,
        fgTools: never,
        recommend: never,
        hardwareInfo: never,
        checkUpdate: never,
      },
    })
    await bootStores(stores)
    expect(stores.prepare.state).toBe('prepared')
    expect(stores.settings.values).toEqual({ upscaler: 'dlss', upscaler_mode: 'quality' })
  })

  test('a refresh that rejects is handled: boot neither rejects nor leaves an unhandled rejection', async () => {
    const boom = () => Promise.reject(new Error('boom'))
    const { stores } = await setup({
      commands: {
        pcChecks: boom,
        launcherStats: boom,
        fgTools: boom,
        recommend: boom,
        hardwareInfo: boom,
        checkUpdate: boom,
      },
    })
    await expect(bootStores(stores)).resolves.toBeUndefined()
    await vi.waitFor(() => expect(stores.update.state.kind).toBe('failed'))
  })

  test('a step of boot that throws is caught too (no unhandled rejection)', async () => {
    const { stores } = await setup({
      commands: {
        hardwareInfo: () =>
          Promise.resolve({ gpu: 'NVIDIA GeForce RTX 3090', vramBytes: 2 ** 34, logicalCores: 8, os: 'W' }),
      },
    })
    const apply = vi.spyOn(stores.settings, 'applyMfgDefault').mockImplementation(() => {
      throw new Error('storage broke')
    })
    await expect(bootStores(stores)).resolves.toBeUndefined()
    await vi.waitFor(() => expect(apply).toHaveBeenCalled())
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

  test('the PC checks wait for the game settings they send: texture detail is the loaded one', async () => {
    let release: (v: Record<string, string>) => void = () => {}
    const { stores, calls } = await setup({
      commands: { loadSettings: () => new Promise((resolve) => (release = resolve)) },
    })
    const booting = bootStores(stores)
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(count(calls, 'pcChecks')).toBe(0)
    release({ texture_detail: '2 levels down' })
    await booting
    await vi.waitFor(() => expect(count(calls, 'pcChecks')).toBe(1))
    expect(calls.pcChecks?.[0]?.[2]).toBe('2 levels down')
  })

  test('boot asks about the saved paths PLAY needs: one refused since the last start is a first-run blocker', async () => {
    const { stores, calls } = await setup({
      commands: {
        checkPath: (key: string) =>
          key === 'gameDir' ? Promise.reject(new Error('Select the folder')) : Promise.resolve(),
      },
    })
    expect(stores.setup.needsSetup).toBe(false)
    await bootStores(stores)
    expect(calls.checkPath?.map(([key]) => key)).toEqual(['gameDir', 'leonidaExe', 'dataDir', 'cacheDir'])
    expect(stores.settings.pathErrors).toEqual({ gameDir: 'Select the folder' })
    expect(stores.screen).toBe('first-run')
  })

  test('the runtime packages are read at boot, and boot does not wait for them', async () => {
    const { stores, calls } = await setup({ commands: { runtimeStatus: () => new Promise(() => {}) } })
    await bootStores(stores)
    expect(count(calls, 'runtimeStatus')).toBe(1)
    expect(stores.runtimes.checked).toBe(false)
  })

  test('a runtimes read that rejects at boot is handled: a notice, no unhandled rejection', async () => {
    const { stores } = await setup({ commands: { runtimeStatus: () => Promise.reject(new Error('no exe')) } })
    await expect(bootStores(stores)).resolves.toBeUndefined()
    await vi.waitFor(() => expect(stores.notices.items.some((n) => n.body === 'no exe')).toBe(true))
  })

  test('the missing runtime packages install themselves once the packages and the card are known (legacy autoInstallRuntimes)', async () => {
    let card: (hardware: Hardware) => void = () => {}
    const { stores, calls } = await setup({
      commands: {
        ...runtimeBackend({ [EXE]: [pkg('agility', 'Missing'), pkg('mfg', 'Missing'), pkg('sdl')] }),
        hardwareInfo: () => new Promise((resolve) => (card = resolve)),
      },
    })
    await bootStores(stores)
    await vi.waitFor(() => expect(stores.runtimes.checked).toBe(true))
    await new Promise((resolve) => setTimeout(resolve, 20))
    // The MFG Unlocker depends on the card: nothing installs before it is known.
    expect(count(calls, 'installRuntimes')).toBe(0)
    card({ gpu: 'NVIDIA GeForce RTX 3090', vramBytes: 2 ** 34, logicalCores: 8, os: 'W' })
    await vi.waitFor(() =>
      expect(calls.installRuntimes).toEqual([
        [EXE, 'agility'],
        [EXE, 'mfg'],
      ]),
    )
    await vi.waitFor(() =>
      expect(stores.notices.items.map((n) => n.title)).toContain('Components installed and verified.'),
    )
  })

  test('an install of an earlier version gets the package this one adds, at the start, on the cards that use it', async () => {
    const before = [pkg('agility'), pkg('sdl'), pkg('dlss'), pkg('fsr'), pkg('streamline')]
    for (const [gpu, installed] of [
      ['NVIDIA GeForce RTX 4070', [[EXE, 'dlss-rr']]],
      ['NVIDIA GeForce GTX 1650', undefined],
      ['AMD Radeon RX 7900 XTX', undefined],
    ] as const) {
      const { stores, calls } = await setup({
        commands: {
          ...runtimeBackend({ [EXE]: [...before, pkg('dlss-rr', 'Missing')] }),
          hardwareInfo: async () => ({ gpu, vramBytes: 2 ** 33, logicalCores: 8, os: 'W' }),
        },
      })
      await bootStores(stores)
      await vi.waitFor(() => expect(stores.runtimes.checked).toBe(true))
      await new Promise((resolve) => setTimeout(resolve, 20))
      await vi.waitFor(() => expect(calls.installRuntimes, gpu).toEqual(installed))
    }
  })

  test('a card that cannot be read does not stop the install: it counts as NVIDIA, without the MFG Unlocker', async () => {
    const { stores, calls } = await setup({
      commands: {
        ...runtimeBackend({ [EXE]: [pkg('dlss', 'Missing'), pkg('mfg', 'Missing')] }),
        hardwareInfo: () => Promise.reject(new Error('no card')),
      },
    })
    await bootStores(stores)
    await vi.waitFor(() => expect(calls.installRuntimes).toEqual([[EXE, 'dlss']]))
  })

  test('a run already on when the packages are read: they install once it ends', async () => {
    const { stores, backend, emit, calls } = await setup({
      commands: runtimeBackend({ [EXE]: [pkg('agility', 'Missing')] }),
    })
    offs.push(await connectStores(stores, backend))
    emit.status(processStatus({ kind: 'play', message: 'Starting Play' }))
    await bootStores(stores)
    await vi.waitFor(() => expect(stores.runtimes.checked).toBe(true))
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(count(calls, 'installRuntimes')).toBe(0)
    emit.status(processStatus({ kind: 'play', active: false, message: '' }))
    await vi.waitFor(() => expect(calls.installRuntimes).toEqual([[EXE, 'agility']]))
  })

  test('the update check is started, but boot does not wait for it', async () => {
    let release: () => void = () => {}
    const { stores, calls } = await setup({
      commands: {
        checkUpdate: () =>
          new Promise((resolve) => {
            release = () =>
              resolve({
                currentVersion: '1',
                latestVersion: '1',
                updateAvailable: false,
                releaseName: '',
                releaseUrl: '',
                notes: '',
                assetSize: null,
              })
          }),
      },
    })
    await bootStores(stores)
    expect(count(calls, 'checkUpdate')).toBe(1)
    expect(stores.update.state.kind).toBe('checking')
    release()
  })
})

describe('watchPaths', () => {
  test('a LEONIDA_CACHE_DIR typed in Advanced reads the pipelines status and the PC checks again when the folder it names changes, not at each edit of the options', async () => {
    const { stores, calls } = await setup()
    offs.push(watchPaths(stores))
    flushSync()
    const names = ['prepareStatus', 'pcChecks']
    const counts = () => names.map((name) => count(calls, name))
    const settle = async () => {
      flushSync()
      await new Promise((resolve) => setTimeout(resolve, 10))
    }
    const start = counts()
    const more = (n: number) => start.map((before) => before + n)
    /** The options as the Advanced field commits them (when it is left). */
    const commit = async (text: string) => {
      stores.settings.setLaunch('advanced', text)
      await settle()
    }
    await commit('LEONIDA_CACHE_DIR=D:/typed')
    expect(counts()).toEqual(more(1))
    // Other variables, the same folder (quoted, moved): nothing is read again.
    await commit('LEONIDA_CACHE_DIR=D:/typed; LEONIDA_X=1')
    await commit('LEONIDA_X=1;LEONIDA_CACHE_DIR="D:/typed"')
    expect(counts()).toEqual(more(1))
    await commit('LEONIDA_X=1;LEONIDA_CACHE_DIR=E:/other')
    expect(counts()).toEqual(more(2))
    // An empty value counts as unset: back to the configured folder.
    await commit('LEONIDA_X=1; LEONIDA_CACHE_DIR=')
    expect(counts()).toEqual(more(3))
    await commit('LEONIDA_X=2')
    expect(counts()).toEqual(more(3))
  })

  test('Mandy’s Direct3D gone, or installed again, reads the pipelines status again, and no other package does', async () => {
    const files = (status: 'Verified' | 'Missing', other: 'Verified' | 'Missing' = 'Verified') =>
      [
        { id: 'agility', status },
        { id: 'fsr', status: other },
      ].map((p) => ({ ...p, title: p.id, detail: '', folder: '', missing: [], mismatched: [] }))
    let packages = files('Missing')
    const { stores, calls } = await setup({ commands: { runtimeStatus: () => Promise.resolve(packages) } })
    offs.push(watchPaths(stores))
    await stores.runtimes.refresh()
    flushSync()
    const before = count(calls, 'prepareStatus')
    packages = files('Verified')
    await stores.runtimes.refresh()
    flushSync()
    expect(count(calls, 'prepareStatus')).toBe(before + 1)
    packages = files('Verified', 'Missing')
    await stores.runtimes.refresh()
    flushSync()
    expect(count(calls, 'prepareStatus')).toBe(before + 1)
  })

  test('after a path change the settings values, runtimes, pipelines status and PC checks are read again', async () => {
    const { stores, calls } = await setup()
    offs.push(watchPaths(stores))
    flushSync()
    const names = ['loadSettings', 'runtimeStatus', 'prepareStatus', 'pcChecks']
    const before = names.map((n) => count(calls, n))
    await stores.settings.setPath('gameDir', 'D:/other-game')
    flushSync()
    for (const [i, name] of names.entries()) {
      await vi.waitFor(() => expect(count(calls, name), name).toBeGreaterThan(before[i] ?? 0))
    }
  })

  test('after a data folder change the PC checks wait for the settings read there, whichever read answers first', async () => {
    const pending: ((values: Record<string, string>) => void)[] = []
    let gate = false
    const { stores, calls } = await setup({
      commands: {
        loadSettings: () =>
          gate ? new Promise<Record<string, string>>((resolve) => pending.push(resolve)) : Promise.resolve({}),
      },
    })
    offs.push(watchPaths(stores))
    flushSync()
    gate = true
    const before = count(calls, 'pcChecks')
    void stores.settings.setPath('dataDir', 'D:/other-data')
    await vi.waitFor(() => expect(pending.length).toBeGreaterThanOrEqual(2))
    expect(count(calls, 'pcChecks')).toBe(before)
    // The first read to answer (the watcher's) is overtaken by the one setPath started: the checks wait for the newer.
    pending[0]?.({ texture_detail: 'stale' })
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(count(calls, 'pcChecks')).toBe(before)
    for (const resolve of pending.slice(1)) resolve({ texture_detail: '2 levels down' })
    await vi.waitFor(() => expect(count(calls, 'pcChecks')).toBeGreaterThan(before))
    expect(calls.pcChecks?.at(-1)?.[2]).toBe('2 levels down')
  })

  test('a new leonida.exe gets its missing packages installed by themselves', async () => {
    const { stores, calls } = await setup({
      commands: runtimeBackend({ [EXE]: [], 'D:/changed/leonida.exe': [pkg('sdl', 'Missing')] }),
    })
    offs.push(watchPaths(stores))
    flushSync()
    await stores.settings.setPath('leonidaExe', 'D:/changed/leonida.exe')
    flushSync()
    await vi.waitFor(() => expect(calls.installRuntimes).toEqual([['D:/changed/leonida.exe', 'sdl']]))
  })

  test('nothing is read at the start, and a launch option change reads nothing', async () => {
    const { stores, calls } = await setup()
    const settingsReads = count(calls, 'loadSettings')
    offs.push(watchPaths(stores))
    flushSync()
    expect(count(calls, 'loadSettings')).toBe(settingsReads)
    stores.settings.setLaunch('displayMode', 'windowed')
    flushSync()
    expect(count(calls, 'loadSettings')).toBe(settingsReads)
    expect(count(calls, 'runtimeStatus')).toBe(0)
  })

  test.each(['gameDir', 'leonidaExe', 'dataDir', 'cacheDir'] as const)('a new %s triggers the reload', async (key) => {
    const { stores, calls } = await setup()
    offs.push(watchPaths(stores))
    flushSync()
    await stores.settings.setPath(key, 'D:/changed')
    flushSync()
    await vi.waitFor(() => expect(count(calls, 'runtimeStatus')).toBeGreaterThan(0))
  })
})
