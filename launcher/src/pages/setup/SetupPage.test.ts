import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent, { type UserEvent } from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import type { Backend } from '../../lib/backend'
import type {
  GameFilesCheck,
  GameFilesProgress,
  LauncherStats,
  Package,
  PrepareState,
  RecommendReport,
  SaveSource,
  SavesAnswer,
  SetupCheck,
} from '../../lib/backend/types'
import { i18n } from '../../lib/i18n/index.svelte'
import { processStatus, testBackend, type TestBackendOptions } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'
import type { Stores } from '../../lib/state/stores'
import CheckRow from './CheckRow.svelte'

function env(): MotionEnv {
  return {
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
}

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  // PC SETUP was opened once on this PC already: the app starts on PLAY (the first opening has its own tests).
})

afterEach(() => {
  vi.restoreAllMocks()
})

const GPU: SetupCheck = {
  id: 'gpu',
  title: 'Graphics card',
  status: 'ok',
  detail: 'RTX',
  admin: false,
  reboot: false,
  measured: { text: '{gpu} · {gb} GB', vars: { gpu: 'RTX 4070', gb: '12' } },
}
const PAGEFILE: SetupCheck = {
  id: 'pagefile',
  title: 'Windows pagefile',
  status: 'bad',
  detail: 'Too small.',
  fix: 'Set to System Managed',
  admin: true,
  reboot: true,
  measured: { text: 'Up to {gb} GB', vars: { gb: '4' } },
  expected: { text: 'System managed or {gb} GB', vars: { gb: '28' } },
}
const HEAP: SetupCheck = {
  id: 'nvprofile',
  title: 'NVIDIA shader heap',
  status: 'warn',
  detail: 'Small.',
  fix: 'Raise it',
  admin: true,
  reboot: false,
}
const PROBLEMS = [GPU, PAGEFILE, HEAP]
const ALL_OK = [GPU, { ...GPU, id: 'hags', title: 'Hardware-accelerated GPU scheduling' }]

interface Options extends TestBackendOptions {
  checks?: SetupCheck[]
  packages?: Package[]
  dialogs?: Partial<Backend['dialogs']>
  gameFiles?: () => Promise<GameFilesCheck>
}

/** The app on a test backend, on the PC SETUP page. `progress` feeds the game files check's events. */
async function openSetup(options: Options = {}) {
  const t = testBackend({
    ...options,
    commands: {
      pcChecks: () => Promise.resolve(options.checks ?? PROBLEMS),
      runtimeStatus: () => Promise.resolve(options.packages ?? []),
      // The backend installs nothing: a missing package stays missing (as when the install at start failed offline).
      installRuntimes: () => Promise.resolve(options.packages ?? []),
      ...(options.gameFiles ? { checkGameFiles: options.gameFiles } : {}),
      ...options.commands,
    },
  })
  let progress: (p: GameFilesProgress) => void = () => {}
  const backend: Backend = {
    ...t.backend,
    events: {
      ...t.backend.events,
      onGameFilesProgress: (h) => {
        progress = h
        return Promise.resolve(() => {})
      },
    },
    dialogs: { ...t.backend.dialogs, ...options.dialogs },
  }
  render(App, {
    backend,
    motionEnv: env(),
    onready: (s: Stores) => {
      stores = s
    },
  })
  await screen.findByRole('tablist')
  const user = userEvent.setup()
  await user.click(screen.getByRole('tab', { name: /(PC|Mac) Setup/ }))
  await screen.findByRole('heading', { name: /^(PC|Mac) Setup$/ })
  return { t, user, progress: (p: GameFilesProgress) => progress(p) }
}

const row = (title: string): HTMLElement => {
  const found = screen.getByText(title).closest('li')
  if (!found) throw new Error(`no row ${title}`)
  return found
}

const missing = (id: string): Package => ({
  id,
  title: `Package ${id}`,
  detail: '',
  folder: id,
  status: 'Missing',
  missing: [],
  mismatched: [],
})

describe('the head', () => {
  test('the title sits word by word in masks, so it can rise as the mockup does', async () => {
    await openSetup()
    const heading = await screen.findByRole('heading', { level: 2, name: 'PC Setup' })
    expect([...heading.querySelectorAll('.w > span')].map((w) => w.textContent)).toEqual(['PC', 'Setup'])
  })

  test('the summary counts the rows that are fine and the ones to fix', async () => {
    await openSetup()
    // gpu ok, pagefile bad, heap warn, shaders (prepared) ok
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('2 of 4 OK · 2 to fix'))
  })

  test('the part to fix stands out on its own, in bold, as in the mockup', async () => {
    await openSetup()
    await waitFor(() => expect(within(screen.getByTestId('setup-summary')).getByText('2 to fix').tagName).toBe('B'))
  })

  test('with nothing to fix it says all are OK', async () => {
    await openSetup({ checks: ALL_OK })
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('All 3 OK'))
  })

  test('shaders not compiled yet are to do, not OK: the summary never says all are OK then', async () => {
    await openSetup({ checks: ALL_OK, commands: { prepareStatus: () => Promise.resolve({ state: 'not_prepared' }) } })
    await screen.findByRole('button', { name: 'Compile now' })
    const summary = screen.getByTestId('setup-summary')
    await waitFor(() => expect(summary).toHaveTextContent('2 of 3 OK · 1 to do'))
    expect(summary).not.toHaveTextContent('All')
    expect(summary).not.toHaveClass('ok')
  })

  test('with rows to fix as well, both are said, what to fix first', async () => {
    await openSetup({ commands: { prepareStatus: () => Promise.resolve({ state: 'new_driver' }) } })
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('1 of 4 OK · 2 to fix · 1 to do'))
    expect(within(screen.getByTestId('setup-summary')).getByText('2 to fix').tagName).toBe('B')
  })

  test('the summary agrees with the problem count of the top bar badge', async () => {
    await openSetup()
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('2 to fix'))
    expect(screen.getByTestId('setup-badge')).toHaveTextContent(String(stores.setup.problemCount))
    expect(stores.setup.problemCount).toBe(2)
  })

  test('Fix all (n) runs every fix', async () => {
    const { user } = await openSetup()
    const fixAll = vi.spyOn(stores.setup, 'fixAll').mockResolvedValue(undefined)
    await user.click(await screen.findByRole('button', { name: 'Fix all (2)' }))
    expect(fixAll).toHaveBeenCalledTimes(1)
  })

  test('with nothing to fix there is no Fix all: a dead button says less than the summary', async () => {
    await openSetup({ checks: ALL_OK })
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('All 3 OK'))
    expect(screen.queryByRole('button', { name: /^Fix all/ })).toBeNull()
  })

  test('what is to sort out is a group of its own, above the rest', async () => {
    await openSetup()
    const first = await screen.findByRole('region', { name: 'To do' })
    expect(within(first).getByText('Windows pagefile')).toBeInTheDocument()
    expect(within(screen.getByRole('region', { name: 'Card and driver' })).getAllByRole('listitem')).toHaveLength(1)
    expect(document.querySelector('.checks section')).toBe(first)
  })

  test('a warning that only links elsewhere is not counted by Fix all', async () => {
    const link: SetupCheck = { ...HEAP, id: 'gpu', title: 'Graphics card', fix: 'Open Mandy releases', admin: false }
    await openSetup({ checks: [link] })
    await screen.findByRole('button', { name: 'Open Mandy releases' })
    expect(screen.queryByRole('button', { name: /^Fix all/ })).toBeNull()
  })

  test('Check again runs the checks again', async () => {
    const { user, t } = await openSetup()
    await screen.findByText('Windows pagefile')
    const refresh = vi.spyOn(stores.setup, 'refresh')
    const before = t.calls.pcChecks?.length ?? 0
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    expect(refresh).toHaveBeenCalled()
    await waitFor(() => expect(t.calls.pcChecks?.length).toBe(before + 1))
  })

  test('Check again reads the runtime packages again too', async () => {
    const { user, t } = await openSetup()
    await waitFor(() => expect(t.calls.runtimeStatus).toHaveLength(1))
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    await waitFor(() => expect(t.calls.runtimeStatus).toHaveLength(2))
  })
})

/** An NVIDIA card: the DLSS packages are for it. */
const NVIDIA = {
  hardwareInfo: () => Promise.resolve({ gpu: 'NVIDIA GeForce RTX 4070', vramBytes: 1, logicalCores: 8, os: 'W' }),
}

/** The launcher's own install at start has been tried (the harness backend installs nothing) and is over. */
async function startInstallTried(t: { calls: Record<string, unknown[][]> }) {
  await waitFor(() => expect(t.calls.installRuntimes?.length ?? 0).toBeGreaterThan(0))
  await waitFor(() => expect(stores.runtimes.busy).toBe(false))
}

describe('Check again during an install', () => {
  test('does not read the runtime packages while one installs (the stale answer would race the install)', async () => {
    let finish: (list: Package[]) => void = () => {}
    // On an NVIDIA card the missing DLSS installs itself at start: that install is the one at work.
    const { user, t } = await openSetup({
      packages: [missing('dlss')],
      commands: { ...NVIDIA, installRuntimes: () => new Promise<Package[]>((resolve) => (finish = resolve)) },
    })
    await waitFor(() => expect(stores.runtimes.busy).toBe(true))
    const reads = t.calls.runtimeStatus?.length ?? 0
    const checks = t.calls.pcChecks?.length ?? 0
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    // The PC checks run again; the packages are left to the install.
    await waitFor(() => expect(t.calls.pcChecks?.length).toBe(checks + 1))
    expect(t.calls.runtimeStatus).toHaveLength(reads)
    finish([])
    await waitFor(() => expect(stores.runtimes.busy).toBe(false))
  })
})

describe('before the checks have run', () => {
  test('while they load, the summary says nothing', async () => {
    await openSetup({ commands: { pcChecks: () => new Promise<SetupCheck[]>(() => {}) } })
    expect(screen.getByTestId('setup-summary')).toBeEmptyDOMElement()
  })

  test('when they failed, it does not claim OK: it says the checks have not run, and Check again is there', async () => {
    const { user, t } = await openSetup({ commands: { pcChecks: () => Promise.reject('The checks crashed') } })
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    const summary = screen.getByTestId('setup-summary')
    expect(summary).toHaveTextContent('The PC checks have not run yet. Press Check again.')
    expect(summary).not.toHaveTextContent('OK')
    expect(screen.queryByRole('button', { name: /^Fix all/ })).toBeNull()
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    await waitFor(() => expect(t.calls.pcChecks?.length).toBe(2))
  })

  test('once they ran, the summary counts again', async () => {
    let calls = 0
    const { user } = await openSetup({
      commands: { pcChecks: () => (++calls === 1 ? Promise.reject('The checks crashed') : Promise.resolve(ALL_OK)) },
    })
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('have not run yet'))
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('All 3 OK'))
  })
})

describe('a row at work', () => {
  test('is neither fine nor to fix: the summary does not say "All OK" while a runtime installs', async () => {
    await openSetup({
      checks: ALL_OK,
      packages: [missing('a')],
      // The install the launcher starts by itself is still at work.
      commands: { installRuntimes: () => new Promise(() => {}) },
    })
    await waitFor(() => expect(stores.runtimes.busy).toBe(true))
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('3 of 4 OK'))
    expect(screen.getByTestId('setup-summary')).not.toHaveTextContent('All')
    expect(screen.getByTestId('setup-summary')).not.toHaveTextContent('to fix')
  })
})

describe('runtime packages that do not match', () => {
  const mismatched: Package = { ...missing('dlss'), status: 'Installed' }

  test('the row is a warning that names the package and reinstalls it by its id', async () => {
    const { user } = await openSetup({ checks: ALL_OK, packages: [mismatched], commands: NVIDIA })
    const installMany = vi.spyOn(stores.runtimes, 'installMany').mockResolvedValue(undefined)
    await screen.findByText("Mandy's components")
    expect(row("Mandy's components")).toHaveTextContent('Files do not match their SHA-256: Package dlss')
    expect(screen.getByTestId('setup-summary')).toHaveTextContent('3 of 4 OK · 1 to fix')
    await user.click(screen.getByRole('button', { name: 'Install' }))
    expect(installMany).toHaveBeenCalledExactlyOnceWith(['dlss'])
  })
})

describe('a failed install, by the packages this card uses', () => {
  test('a package this card does not use, still missing after an install, does not make the next problem a failed install', async () => {
    // An AMD card: DLSS is not used here and stays missing; the Agility SDK's files do not match.
    let list: Package[] = [{ ...missing('agility'), status: 'Installed' }, missing('dlss')]
    const { user } = await openSetup({
      checks: ALL_OK,
      commands: {
        runtimeStatus: () => Promise.resolve(list),
        installRuntimes: (_exe, id) => {
          list = list.map((p) => (p.id === id ? { ...p, status: 'Verified' as const } : p))
          return Promise.resolve(list)
        },
      },
    })
    await waitFor(() => expect(stores.hardware.current?.gpu).toBe('Sample GPU 12 GB'))
    await screen.findByText("Mandy's components")
    await user.click(within(row("Mandy's components")).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(row("Mandy's components")).toHaveTextContent('All installed'))
    // The Agility SDK's files are changed again: Check again finds them.
    list = list.map((p) => (p.id === 'agility' ? { ...p, status: 'Installed' as const } : p))
    await user.click(screen.getByRole('button', { name: 'Check again' }))
    await waitFor(() => expect(row("Mandy's components")).toHaveTextContent('Files do not match their SHA-256'))
    // The last install did all it had to for this card: the row offers the install again, not the files dialog.
    expect(within(row("Mandy's components")).getByRole('button', { name: 'Install' })).toBeInTheDocument()
    expect(within(row("Mandy's components")).queryByRole('button', { name: 'Choose files…' })).not.toBeInTheDocument()
  })
})

describe('the top bar badge', () => {
  test('is 1 when only a runtime package is missing', async () => {
    await openSetup({ checks: ALL_OK, packages: [missing('dlss')], commands: NVIDIA })
    expect(await screen.findByTestId('setup-badge')).toHaveTextContent('1')
    expect(stores.setup.problemCount).toBe(0)
  })

  test('a package this card does not use is listed but not counted: DLSS on an AMD card', async () => {
    await openSetup({ checks: ALL_OK, packages: [missing('dlss')] })
    await waitFor(() => expect(stores.hardware.current?.gpu).toBe('Sample GPU 12 GB'))
    expect(await screen.findByText(/Not used on this card: Package dlss/)).toBeInTheDocument()
    expect(screen.getByTestId('setup-summary')).toHaveTextContent('All 4 OK')
    expect(screen.queryByTestId('setup-badge')).not.toBeInTheDocument()
  })

  test('equals the summary count when checks and packages are mixed', async () => {
    await openSetup({ packages: [missing('dlss')], commands: NVIDIA })
    await waitFor(() => expect(screen.getByTestId('setup-summary')).toHaveTextContent('3 to fix'))
    expect(screen.getByTestId('setup-badge')).toHaveTextContent('3')
  })
})

describe('the rows', () => {
  test('one row per check, with the measured value and what is needed', async () => {
    await openSetup()
    await screen.findByText('Windows pagefile')
    const pagefile = row('Windows pagefile')
    expect(pagefile).toHaveTextContent('Up to 4 GB')
    expect(pagefile).toHaveTextContent('expected: System managed or 28 GB')
    expect(within(pagefile).getByText('Admin')).toBeInTheDocument()
    expect(within(pagefile).getByText('Restart')).toBeInTheDocument()
    expect(row('Graphics card')).toHaveTextContent('RTX 4070 · 12 GB')
    expect(within(row('Graphics card')).getByText('OK')).toBeInTheDocument()
  })

  test('the shaders row is there, and shows the compiled pipelines', async () => {
    await openSetup()
    await screen.findByText('Windows pagefile')
    expect(row('Shaders')).toHaveTextContent('All ready (400)')
  })

  test('during the first session the shaders row is right from "The pipeline list is made" on, not at the run’s end', async () => {
    let state: PrepareState = 'not_prepared'
    const { t } = await openSetup({
      scenario: 'first-start',
      commands: { prepareStatus: () => Promise.resolve({ state }) },
    })
    t.emit.status(processStatus({ message: 'Starting Play' }))
    t.emit.log([{ source: 'stdout', text: '60 fps, 16.6 ms/frame' }])
    await waitFor(() => expect(stores.run.state.kind).toBe('playing'))
    await screen.findByText('Shaders')
    expect(row('Shaders')).toHaveTextContent('Not compiled yet')
    state = 'prepared'
    t.emit.stats({
      preparedFor: {
        exeSha256: 'a'.repeat(64),
        gpu: 'Sample GPU 12 GB',
        driver: '999.99',
        cacheDir: 'C:\\Example',
        direct3d: '',
      },
      ready: 400,
    })
    await waitFor(() => expect(row('Shaders')).toHaveTextContent('All ready (400)'))
    expect(stores.run.state.kind).toBe('playing')
  })

  test('a row has its fix button: it calls setup.fix with the id', async () => {
    const { user, t } = await openSetup()
    const fix = vi.spyOn(stores.setup, 'fix')
    await user.click(await screen.findByRole('button', { name: 'Set to System managed' }))
    expect(fix).toHaveBeenCalledExactlyOnceWith('pagefile')
    await waitFor(() => expect(t.calls.pcFix?.[0]?.[1]).toBe('pagefile'))
  })

  test('what the fix answered stays on the row, the refusal too', async () => {
    const { user } = await openSetup({
      commands: {
        pcFix: (_config, id) =>
          id === 'pagefile' ? Promise.resolve('System managed · restart Windows') : Promise.reject('Access refused'),
      },
    })
    await user.click(await screen.findByRole('button', { name: 'Set to System managed' }))
    await waitFor(() => expect(row('Windows pagefile')).toHaveTextContent('System managed · restart Windows'))
    await user.click(screen.getByRole('button', { name: 'Raise it' }))
    await waitFor(() => expect(row('Shader memory (NVIDIA)')).toHaveTextContent('Access refused'))
  })

  test('Set up now on Linux shows how far the download is, and Stop ends it', async () => {
    const runner: SetupCheck = {
      id: 'runner',
      title: 'Proton / Wine runner',
      status: 'warn',
      detail: 'No Proton',
      fix: 'Set up now',
      admin: false,
      reboot: false,
      measured: { text: 'Not found', vars: {} },
    }
    let end: (why: string) => void = () => {}
    const { user, t } = await openSetup({
      checks: [GPU, runner],
      commands: {
        pcFix: () => new Promise<string>((_, reject) => (end = reject)),
        cancelPcFix: () => {
          end('Operation canceled')
          return Promise.resolve()
        },
      },
    })
    const proton = () => row('Proton / Wine runner')
    await user.click(await within(proton()).findByRole('button', { name: 'Set up now' }))
    await waitFor(() => expect(t.calls.pcFix).toHaveLength(1))
    t.emit.pcFixProgress({ id: 'runner', message: 'Downloading', bytes: 150 * 1024 ** 2, total: 600 * 1024 ** 2 })
    await waitFor(() => expect(proton()).toHaveTextContent('Downloading · 150 of 600 MB'))
    expect(within(proton()).getByRole('progressbar')).toHaveAttribute('aria-valuenow', '25')
    const stop = within(proton()).getByRole('button', { name: 'Stop' })
    expect(stop).toBeEnabled()
    await user.click(stop)
    await waitFor(() => expect(within(proton()).getByRole('button', { name: 'Set up now' })).toBeEnabled())
    expect(t.calls.cancelPcFix).toHaveLength(1)
    expect(proton()).not.toHaveTextContent('Operation canceled')
  })

  test('Compile now waits while runtime packages install', async () => {
    await openSetup({
      scenario: 'first-start',
      packages: [missing('agility')],
      commands: { installRuntimes: () => new Promise(() => {}) },
    })
    await waitFor(() => expect(stores.runtimes.busy).toBe(true))
    expect(await screen.findByRole('button', { name: 'Compile now' })).toBeDisabled()
  })

  test('Compile now waits while an NVIDIA profile run is active, and the run starts nothing', async () => {
    const { user, t } = await openSetup({ scenario: 'first-start' })
    const prepare = vi.spyOn(stores.run, 'prepare').mockResolvedValue(undefined)
    t.emit.status(processStatus({ kind: 'profile', message: 'Applying NVIDIA shader profile' }))
    await waitFor(() => expect(stores.profileActive.current).toBe(true))
    const compileNow = await screen.findByRole('button', { name: 'Compile now' })
    expect(compileNow).toBeDisabled()
    await user.click(compileNow)
    expect(prepare).not.toHaveBeenCalled()
    t.emit.status(processStatus({ kind: 'profile', active: false, message: '' }))
    await waitFor(() => expect(compileNow).toBeEnabled())
  })

  test('Compile now waits while a recommend answer writes the settings file, and the run starts nothing', async () => {
    let finish: (report: RecommendReport | null) => void = () => undefined
    const report: RecommendReport = {
      new_install: true,
      answer: null,
      changes: 1,
      hardware: { summary: 'Sample GPU, 12 GB' },
      settings: [
        { key: 'frame_rate', launcher_option: null, current: 'default', proposed: '60', change: true, reason: '' },
      ],
    }
    const { user } = await openSetup({
      scenario: 'first-start',
      commands: {
        recommend: (_config: unknown, action: string) =>
          action === 'read'
            ? Promise.resolve(structuredClone(report))
            : new Promise<RecommendReport | null>((resolve) => (finish = resolve)),
      } as never,
    })
    await stores.recommend.refresh()
    const answer = stores.recommend.apply()
    const compileNow = await screen.findByRole('button', { name: 'Compile now' })
    await waitFor(() => expect(compileNow).toBeDisabled())
    const prepare = vi.spyOn(stores.run, 'prepare')
    await user.click(compileNow)
    expect(prepare).not.toHaveBeenCalled()
    finish(null)
    await answer
    await waitFor(() => expect(compileNow).toBeEnabled())
  })

  test('Compile now starts the preparation', async () => {
    const { user } = await openSetup({ scenario: 'first-start' })
    const prepare = vi.spyOn(stores.run, 'prepare').mockResolvedValue(undefined)
    await user.click(await screen.findByRole('button', { name: 'Compile now' }))
    expect(prepare).toHaveBeenCalledTimes(1)
    expect(row('Shaders')).toHaveTextContent('Not compiled yet')
  })

  test('a missing runtime package offers Install; after a failed install, Choose files for that package', async () => {
    const { user, t } = await openSetup({ packages: [missing('dlss')], commands: NVIDIA })
    await startInstallTried(t)
    const install = vi.spyOn(stores.runtimes, 'install').mockResolvedValue(undefined)
    const importFiles = vi.spyOn(stores.runtimes, 'importFiles').mockResolvedValue(undefined)
    await screen.findByText("Mandy's components")
    expect(row("Mandy's components")).toHaveTextContent('Package dlss')
    await user.click(screen.getByRole('button', { name: 'Install' }))
    expect(install).toHaveBeenCalledExactlyOnceWith(null)
    await user.click(await screen.findByRole('button', { name: 'Choose files…' }))
    expect(importFiles).toHaveBeenCalledExactlyOnceWith('dlss')
  })

  describe('the runtime folder controls', () => {
    const present = (id: string): Package => ({ ...missing(id), status: 'Verified' })
    // user-event installs its own clipboard when it is set up, so the spy goes on after `openSetup`.
    const clipboard = () => vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined)
    /** The folders are behind a button of the row: closed until they are asked for. */
    const openFolders = async (user: UserEvent) => {
      const button = await screen.findByRole('button', { name: 'Folders' })
      expect(screen.queryByRole('button', { name: 'Copy the path of the components folder' })).toBeNull()
      await user.click(button)
      expect(button).toHaveAttribute('aria-expanded', 'true')
    }

    test('an Open button per package that is on disk calls runtimes.openFolder with its id', async () => {
      const { user } = await openSetup({ packages: [present('a'), missing('b'), present('c')] })
      const openFolder = vi.spyOn(stores.runtimes, 'openFolder').mockResolvedValue(undefined)
      await openFolders(user)
      expect(screen.queryByRole('button', { name: 'Open Package b' })).toBeNull()
      await user.click(screen.getByRole('button', { name: 'Open Package c' }))
      expect(openFolder).toHaveBeenCalledExactlyOnceWith('c')
      await user.click(screen.getByRole('button', { name: 'Open Package a' }))
      expect(openFolder).toHaveBeenLastCalledWith('a')
    })

    test('Copy the path of the components folder writes the folder of leonida.exe and says so', async () => {
      const { user } = await openSetup({ packages: [present('a')] })
      const write = clipboard()
      await openFolders(user)
      await user.click(await screen.findByRole('button', { name: 'Copy the path of the components folder' }))
      expect(write).toHaveBeenCalledExactlyOnceWith('C:\\Example\\Leonida')
      await waitFor(() => expect(stores.notices.items).toHaveLength(1))
      expect(stores.notices.items[0]).toMatchObject({ tone: 'info', title: 'Path of the components folder copied.' })
    })

    test('the copy shows an error notice when the clipboard refuses', async () => {
      const { user } = await openSetup({ packages: [present('a')] })
      clipboard().mockRejectedValue(new Error('Clipboard blocked'))
      await openFolders(user)
      await user.click(await screen.findByRole('button', { name: 'Copy the path of the components folder' }))
      await waitFor(() => expect(stores.notices.items).toHaveLength(1))
      expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'Clipboard blocked' })
    })

    test('without a leonida.exe path both are disabled and nothing is copied', async () => {
      const { user } = await openSetup({ packages: [present('a')] })
      const write = clipboard()
      await openFolders(user)
      const copy = await screen.findByRole('button', { name: 'Copy the path of the components folder' })
      expect(copy).toBeEnabled()
      await stores.settings.setPath('leonidaExe', '')
      await waitFor(() => expect(copy).toBeDisabled())
      expect(screen.getByRole('button', { name: 'Open Package a' })).toBeDisabled()
      await user.click(copy)
      expect(write).not.toHaveBeenCalled()
    })
  })

  test('without motion, the rows do not stagger', async () => {
    await openSetup()
    await screen.findByText('Graphics card')
    const item = row('Graphics card')
    expect(item.getAttribute('style') ?? '').not.toContain('animation-delay')
  })
})

describe('CheckRow motion', () => {
  const model = {
    id: 'gpu',
    tone: 'ok' as const,
    title: 'Graphics card',
    detail: 'RTX',
    expected: null,
    flags: [],
    progress: null,
    action: null,
  }
  const base = { result: undefined, busy: false, onaction: () => {} }

  test('with motion on, row i comes in after 300 + 35 i ms', () => {
    render(CheckRow, { props: { ...base, row: model, index: 0, animate: true } })
    expect(screen.getByRole('listitem').getAttribute('style')).toContain('animation-delay: 300ms')
  })

  test('row 4 waits 440 ms', async () => {
    const { rerender } = render(CheckRow, { props: { ...base, row: model, index: 0, animate: true } })
    await rerender({ ...base, row: model, index: 4, animate: true })
    expect(screen.getByRole('listitem').getAttribute('style')).toContain('animation-delay: 440ms')
  })

  test('with motion off there is no delay and no entrance class', () => {
    render(CheckRow, { props: { ...base, row: model, index: 4, animate: false } })
    const item = screen.getByRole('listitem')
    expect(item.getAttribute('style') ?? '').not.toContain('animation-delay')
    expect(item).not.toHaveClass('in')
  })

  test('the folder buttons of a runtimes row are disabled while the root is missing', async () => {
    const folders = [{ id: 'a', name: 'Package a' }]
    render(CheckRow, { props: { ...base, row: { ...model, folders }, index: 0, animate: false, rootMissing: true } })
    await userEvent.setup().click(screen.getByRole('button', { name: 'Folders' }))
    expect(screen.getByRole('button', { name: 'Open Package a' })).toBeDisabled()
    expect(screen.getByRole('button', { name: 'Copy the path of the components folder' })).toBeDisabled()
  })

  test('a plain row has no folder buttons', () => {
    render(CheckRow, { props: { ...base, row: model, index: 0, animate: false } })
    expect(screen.queryByRole('button', { name: 'Folders' })).toBeNull()
  })

  test('a busy row shows its progress bar', () => {
    render(CheckRow, {
      props: { ...base, row: { ...model, tone: 'busy' as const, progress: 0.43 }, index: 0, animate: false },
    })
    expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '43')
  })
})

describe('what a screen reader gets from a row', () => {
  const base = { result: undefined, busy: false, onaction: () => {}, index: 0, animate: false }
  const model = { id: 'x', title: 'Thing', detail: 'd', expected: null, flags: [], progress: null, action: null }

  test.each([
    ['warn', 'Warning'],
    ['bad', 'Problem'],
    ['rec', 'Recommendation'],
    ['busy', 'In progress'],
    ['ok', 'OK'],
  ] as const)('a %s row says its status in words (%s), not only with its icon', (tone, word) => {
    render(CheckRow, { props: { ...base, row: { ...model, tone } } })
    expect(screen.getByRole('listitem')).toHaveTextContent(word)
  })

  test('the status word of a problem row is not the icon (the icon stays hidden from readers)', () => {
    render(CheckRow, { props: { ...base, row: { ...model, tone: 'bad' as const } } })
    const item = screen.getByRole('listitem')
    expect(item.querySelector('.ic')).toHaveAttribute('aria-hidden', 'true')
    expect(within(item).getByText('Problem', { exact: false })).not.toHaveAttribute('aria-hidden')
  })
})

describe('This PC', () => {
  test('shows the card, the video memory, the driver and the preset', async () => {
    await openSetup()
    const card = screen.getByRole('heading', { name: 'This PC' }).closest('section')
    expect(card).not.toBeNull()
    const pc = within(card as HTMLElement)
    await waitFor(() => expect(pc.getByText('Sample GPU 12 GB')).toBeInTheDocument())
    expect(pc.getByText('12 GB')).toBeInTheDocument()
    expect(pc.getByText('999.99')).toBeInTheDocument()
    expect(pc.getByText('Series X')).toBeInTheDocument()
  })

  test('on a Mac, neither a video memory nor a driver of its own: it has none', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    const mac = {
      platform: 'macos',
      gpu: 'Apple M4 Max',
      vramBytes: null,
      logicalCores: 16,
      os: 'macOS 26',
      driver: null,
    }
    await openSetup({ commands: { hardwareInfo: () => Promise.resolve(mac) } })
    const pc = within(screen.getByRole('heading', { name: 'This Mac' }).closest('section') as HTMLElement)
    await waitFor(() => expect(pc.getByText('Apple M4 Max')).toBeInTheDocument())
    expect(pc.queryByText('Video memory')).toBeNull()
    expect(pc.queryByText('Driver')).toBeNull()
    expect(pc.queryByText('—')).toBeNull()
  })
})

describe('the side column (four cards: it scrolls at 1040 × 700)', () => {
  /** The body of the rule `selector { … }` in SetupPage.svelte's style. */
  function rule(selector: string): string {
    const source = readFileSync(resolve(process.cwd(), 'src/pages/setup/SetupPage.svelte'), 'utf8')
    const style = /<style>([\s\S]*)<\/style>/.exec(source)?.[1] ?? ''
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    return new RegExp(`(?:^|\\n)\\s*${escaped} \\{([^}]*)\\}`).exec(style)?.[1] ?? ''
  }

  test('ends with a scroll hint after its cards, which screen readers skip', async () => {
    await openSetup()
    const side = screen.getByRole('heading', { name: 'This PC' }).closest('.side')
    expect(side?.lastElementChild).toHaveClass('more')
    expect(side?.lastElementChild).toHaveAttribute('aria-hidden', 'true')
  })

  test('the hint is a sticky layer over the last cards, driven by the scroll alone; the column itself has no mask', () => {
    const hint = rule('.more')
    expect(hint).toContain('position: sticky')
    expect(hint).toContain('bottom: 0')
    expect(hint).toContain('pointer-events: none')
    // No clock: the scroll position drives it, so nothing runs while the column stands still.
    expect(hint).toMatch(/animation-timeline: scroll\(/)
    // A mask on the scrolling column turns off the cards' backdrop blur (checked in Edge).
    expect(rule('.side')).toContain('overflow-y: auto')
    expect(rule('.side')).not.toMatch(/mask/)
  })
})

describe('Something wrong?', () => {
  test('Copy my PC info calls setup.copyInfo', async () => {
    const { user } = await openSetup()
    const copy = vi.spyOn(stores.setup, 'copyInfo').mockResolvedValue(undefined)
    await user.click(screen.getByRole('button', { name: /Copy my PC info/ }))
    expect(copy).toHaveBeenCalledTimes(1)
  })

  test('Export logs: one notice, the store\u2019s own, when it works', async () => {
    const { user, t } = await openSetup()
    await user.click(screen.getByRole('button', { name: /Export logs/ }))
    await waitFor(() => expect(t.calls.saveLogs).toHaveLength(1))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    // "Check it before sharing": a warning, which stays until closed.
    expect(stores.notices.items[0]).toMatchObject({ tone: 'warn' })
    expect(stores.notices.items[0]?.title).toContain('sample.zip')
  })

  test('Export logs: when it fails, one error notice (the store\u2019s), and nothing escapes', async () => {
    const unhandled = vi.fn()
    process.on('unhandledRejection', unhandled)
    const { user } = await openSetup({ commands: { saveLogs: () => Promise.reject('Disk full') } })
    await user.click(screen.getByRole('button', { name: /Export logs/ }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'Disk full' })
    await new Promise((r) => setTimeout(r, 20))
    process.off('unhandledRejection', unhandled)
    expect(unhandled).not.toHaveBeenCalled()
    expect(stores.notices.items).toHaveLength(1)
  })

  test('the diagnostic switch sets setup.diagnostic', async () => {
    const { user } = await openSetup()
    const toggle = screen.getByRole('switch', { name: 'Run in diagnostic mode' })
    expect(toggle).toHaveAttribute('aria-checked', 'false')
    await user.click(toggle)
    expect(stores.setup.diagnostic).toBe(true)
    expect(toggle).toHaveAttribute('aria-checked', 'true')
    await user.click(toggle)
    expect(stores.setup.diagnostic).toBe(false)
  })
})

describe('the diagnostic switch while a recommend answer runs', () => {
  test('disabled while the answer runs, back when it ends', async () => {
    let finish: (r: RecommendReport | null) => void = () => undefined
    const report: RecommendReport = {
      new_install: true,
      answer: null,
      changes: 1,
      hardware: { summary: 'Sample GPU, 12 GB' },
      settings: [
        { key: 'frame_rate', launcher_option: null, current: 'default', proposed: '60', change: true, reason: '' },
      ],
    }
    await openSetup({
      commands: {
        recommend: (_config, action) =>
          action === 'read' ? Promise.resolve(report) : new Promise((resolve) => (finish = resolve)),
      },
    })
    await stores.recommend.refresh()
    await waitFor(() => expect(stores.recommend.report).not.toBeNull())
    const toggle = screen.getByRole('switch', { name: 'Run in diagnostic mode' })
    expect(toggle).toBeEnabled()
    const answer = stores.recommend.apply()
    await waitFor(() => expect(toggle).toBeDisabled())
    finish(null)
    await answer
    await waitFor(() => expect(toggle).toBeEnabled())
  })
})

describe('Game files', () => {
  const PROGRESS: GameFilesProgress = {
    doneFiles: 421,
    totalFiles: 1284,
    doneBytes: 3 * 1024 ** 3,
    totalBytes: 12 * 1024 ** 3,
    file: 'a.rpf',
  }
  const OK: GameFilesCheck = { state: 'ok', total: 1284, problems: [], bytes: 1, seconds: 1, checkedAt: 1 }

  test('idle, then checking with its progress and Cancel, then done', async () => {
    let finish: (r: GameFilesCheck) => void = () => {}
    const { user, t, progress } = await openSetup({
      gameFiles: () => new Promise<GameFilesCheck>((resolve) => (finish = resolve)),
    })
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    expect(within(card).queryByRole('button', { name: 'Cancel' })).toBeNull()
    await user.click(within(card).getByRole('button', { name: 'Check all files' }))
    expect(t.calls.checkGameFiles).toHaveLength(1)
    await waitFor(() => expect(within(card).getByRole('button', { name: 'Cancel' })).toBeInTheDocument())
    expect(within(card).queryByRole('button', { name: 'Check all files' })).toBeNull()
    progress(PROGRESS)
    await waitFor(() => expect(card).toHaveTextContent('421 / 1,284 files · 3 of 12 GB'))
    finish(OK)
    await waitFor(() => expect(card).toHaveTextContent('All 1,284 files match · checked just now'))
    expect(within(card).getByRole('button', { name: 'Check all files' })).toBeInTheDocument()
  })

  test('Cancel calls gamefiles.cancel', async () => {
    const { user, t } = await openSetup({ gameFiles: () => new Promise<GameFilesCheck>(() => {}) })
    await user.click(screen.getByRole('button', { name: 'Check all files' }))
    await user.click(await screen.findByRole('button', { name: 'Cancel' }))
    expect(t.calls.cancelGameFilesCheck).toHaveLength(1)
  })

  test('a Cancel the backend refuses shows an error notice with its message', async () => {
    const { user } = await openSetup({
      gameFiles: () => new Promise<GameFilesCheck>(() => {}),
      commands: { cancelGameFilesCheck: () => Promise.reject('No check is running') },
    })
    await user.click(screen.getByRole('button', { name: 'Check all files' }))
    await user.click(await screen.findByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'No check is running' })
  })

  test('files that differ are listed with what is wrong', async () => {
    const bad: GameFilesCheck = {
      ...OK,
      state: 'bad',
      problems: [{ name: 'x.rpf', kind: 'missing', found: null, expected: 10 }],
    }
    const { user } = await openSetup({ gameFiles: () => Promise.resolve(bad) })
    await user.click(screen.getByRole('button', { name: 'Check all files' }))
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    await waitFor(() => expect(card).toHaveTextContent('1 of 1,284 files differ from the package'))
    expect(card).toHaveTextContent('x.rpf')
    expect(card).toHaveTextContent('missing')
  })

  test('a check that fails shows the backend message', async () => {
    const { user } = await openSetup({ gameFiles: () => Promise.reject('Folder not readable') })
    await user.click(screen.getByRole('button', { name: 'Check all files' }))
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    await waitFor(() => expect(card).toHaveTextContent('Folder not readable'))
  })

  test('a check that fails shows the backend message in the window\u2019s language when the table has it', async () => {
    const { user } = await openSetup({
      gameFiles: () => Promise.reject('Choose the game folder in Settings \u2192 Game & Paths first.'),
    })
    i18n.setLang('fr')
    await user.click(await screen.findByRole('button', { name: 'Vérifier tous les fichiers' }))
    const card = screen.getByRole('heading', { name: 'Fichiers du jeu' }).closest('section') as HTMLElement
    await waitFor(() => expect(card).toHaveTextContent('Choisis d\u2019abord le dossier du jeu'))
  })

  test('the size problem keeps a no-break space between the count and its unit in French', async () => {
    const bad: GameFilesCheck = {
      ...OK,
      state: 'bad',
      problems: [{ name: 'x.rpf', kind: 'size', found: 10, expected: 20 }],
    }
    const { user } = await openSetup({ gameFiles: () => Promise.resolve(bad) })
    i18n.setLang('fr')
    await user.click(await screen.findByRole('button', { name: 'Vérifier tous les fichiers' }))
    const card = screen.getByRole('heading', { name: 'Fichiers du jeu' }).closest('section') as HTMLElement
    await waitFor(() => expect(card.textContent).toContain('x.rpf'))
    expect(card.textContent).toContain('10\u00a0octets, 20 attendus')
  })

  test('the text and the status are not both read: the text is hidden from readers once it says what the status says', async () => {
    let finish: (r: GameFilesCheck) => void = () => {}
    const { user, progress } = await openSetup({
      gameFiles: () => new Promise<GameFilesCheck>((resolve) => (finish = resolve)),
    })
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    const text = () => card.querySelector('p.txt') as HTMLElement
    expect(text()).toHaveAttribute('aria-hidden', 'true')
    await user.click(within(card).getByRole('button', { name: 'Check all files' }))
    progress(PROGRESS)
    await waitFor(() => expect(text()).toHaveTextContent('421 / 1,284 files'))
    // while checking, the status says only "Starting...": the counts stay readable
    expect(text()).not.toHaveAttribute('aria-hidden')
    finish(OK)
    await waitFor(() => expect(text()).toHaveTextContent('All 1,284 files match'))
    expect(text()).toHaveAttribute('aria-hidden', 'true')
  })

  test('the bar is a progressbar named after the card, with the share of bytes read', async () => {
    let finish: (r: GameFilesCheck) => void = () => {}
    const { user, progress } = await openSetup({
      gameFiles: () => new Promise<GameFilesCheck>((resolve) => (finish = resolve)),
    })
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    await user.click(within(card).getByRole('button', { name: 'Check all files' }))
    const bar = await within(card).findByRole('progressbar', { name: 'Game files' })
    // Nothing read yet: it does not claim a value.
    expect(bar).not.toHaveAttribute('aria-valuenow')
    progress(PROGRESS)
    await waitFor(() => expect(bar).toHaveAttribute('aria-valuenow', '25'))
    expect(bar).toHaveAttribute('aria-valuemin', '0')
    expect(bar).toHaveAttribute('aria-valuemax', '100')
    finish(OK)
    await waitFor(() => expect(within(card).getByRole('progressbar')).toHaveAttribute('aria-valuenow', '100'))
  })

  test('the progress counts are not announced; the start and the end are', async () => {
    let finish: (r: GameFilesCheck) => void = () => {}
    const { user, progress } = await openSetup({
      gameFiles: () => new Promise<GameFilesCheck>((resolve) => (finish = resolve)),
    })
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    await user.click(within(card).getByRole('button', { name: 'Check all files' }))
    progress(PROGRESS)
    await waitFor(() => expect(card).toHaveTextContent('421 / 1,284 files'))
    const live = () => [...card.querySelectorAll('[aria-live]:not([aria-live="off"]), [role="status"]')]
    expect(live().length).toBeGreaterThan(0)
    for (const region of live()) expect(region.textContent).not.toContain('421')
    finish(OK)
    await waitFor(() =>
      expect(
        live()
          .map((r) => r.textContent)
          .join(' '),
      ).toContain('All 1,284 files match'),
    )
  })

  test('a cancelled check says so', async () => {
    const { user } = await openSetup({ gameFiles: () => Promise.resolve({ ...OK, state: 'cancelled' }) })
    await user.click(screen.getByRole('button', { name: 'Check all files' }))
    const card = screen.getByRole('heading', { name: 'Game files' }).closest('section') as HTMLElement
    await waitFor(() => expect(card).toHaveTextContent('The check was canceled'))
  })
})

describe('Saves', () => {
  const source = (over: Partial<SaveSource>): SaveSource => ({
    savesDir: 'D:\\Old\\data\\7952987A\\saves',
    kind: 'folder',
    label: 'Old',
    slots: 1,
    newest: 1_765_000_000,
    copied: 0,
    bytes: 0,
    title: null,
    auto: false,
    current: false,
    dataDir: null,
    ...over,
  })
  const SOURCES: SaveSource[] = [
    source({ savesDir: 'C:\\Docs\\Leonida-old\\data\\7952987A\\saves', label: 'Leonida-old', slots: 3 }),
    source({
      savesDir: 'C:\\Local\\Leonida\\d3d12\\data\\7952987A\\saves',
      kind: 'mandy15',
      label: '',
      slots: 2,
      title: 'Sample chapter one',
    }),
    source({ savesDir: 'C:\\Roaming\\app.skuza.vodka\\data\\7952987A\\saves', kind: 'vodka', label: '' }),
    source({
      savesDir: 'C:\\Mandy\\data\\7952987A\\saves-backup-1765000000',
      kind: 'mandyCopy',
      label: '',
      copied: 1_765_000_000,
      bytes: 0,
    }),
  ]
  const card = () => screen.getByRole('heading', { name: 'Import saves?' }).closest('section') as HTMLElement

  test('lists every source found, one row each: its title (or name), then its name and date', async () => {
    await openSetup({ commands: { findSaves: () => Promise.resolve(SOURCES) } })
    const list = await waitFor(() => within(card()).getByRole('radiogroup', { name: 'Saves found' }))
    const rows = within(list).getAllByRole('radio')
    expect(rows).toHaveLength(4)
    expect(within(list).getByRole('radio', { name: /^Leonida-old/ })).toBeInTheDocument()
    expect(within(list).getByRole('radio', { name: /Mandy 1\.5/ })).toBeInTheDocument()
    expect(within(list).getByRole('radio', { name: /^Another port/ })).toBeInTheDocument()
    expect(within(list).getByRole('radio', { name: /^Mandy 2, copy of / })).toBeInTheDocument()
    // The newest story save's title, when its header reads, comes first; its source's name and date under it. The
    // count and the folder are in the row's tooltip only, so the row stays short.
    expect(within(list).getByRole('radio', { name: /^Sample chapter one/ })).toBeInTheDocument()
    expect(
      within(list)
        .getByRole('radio', { name: /^Sample chapter one/ })
        .closest('label'),
    ).toHaveTextContent('Mandy 1.5 · ')
    expect(
      within(list)
        .getByRole('radio', { name: /^Sample chapter one/ })
        .closest('label')?.title,
    ).toContain('2 saves')
    expect(
      within(list)
        .getByRole('radio', { name: /^Leonida-old/ })
        .closest('label'),
    ).not.toHaveTextContent(' · Sample')
    expect(card()).not.toHaveTextContent(/beta/i)
    // Nothing chosen yet: Import waits for a row.
    expect(within(card()).getByRole('button', { name: 'Import' })).toBeDisabled()
  })

  test('a save the game set aside says when, how big, and that it goes back alone', async () => {
    const aside = source({
      savesDir: 'C:\\Mandy\\data\\7952987A\\saves-set-aside\\SARC0001~x.0',
      kind: 'setAside',
      label: '',
      title: 'Sample chapter two',
      bytes: 412_000,
    })
    const { user } = await openSetup({ commands: { findSaves: () => Promise.resolve([aside, ...SOURCES]) } })
    const row = await waitFor(() => within(card()).getByRole('radio', { name: /^Sample chapter two/ }))
    expect(row.closest('label')).toHaveTextContent(/Kept apart · .+ 402 KiB/)
    expect(card()).not.toHaveTextContent('Only this save goes back')
    await user.click(row)
    expect(card()).toHaveTextContent(
      'The game had moved it out of the way. Only this save goes back in its place; the others do not change.',
    )
  })

  test('an autosave shows its title without "(Auto)" and a quiet "auto" on the row’s right', async () => {
    const auto = source({
      savesDir: 'C:\\Auto\\data\\7952987A\\saves',
      label: 'Auto',
      title: 'Sample prologue',
      auto: true,
    })
    await openSetup({ commands: { findSaves: () => Promise.resolve([auto, ...SOURCES]) } })
    const list = await waitFor(() => within(card()).getByRole('radiogroup', { name: 'Saves found' }))
    const row = within(list)
      .getByRole('radio', { name: /^Sample prologue/ })
      .closest('label') as HTMLElement
    expect(row.querySelector('.name')).toHaveTextContent(/^Sample prologue$/)
    expect(row.querySelector('.auto')).toHaveTextContent(/^auto$/)
    expect(row.title.split('\n')[0]).toBe('Sample prologue (autosave)')
    expect(row).not.toHaveTextContent('(Auto)')
    // Only the autosave carries the mention.
    expect(list.querySelectorAll('.auto')).toHaveLength(1)
  })

  const ONLINE = source({
    savesDir: 'C:\\Mandy\\data\\7952987A\\online\\saves-2026-12-21_213005',
    kind: 'beforeOnline',
    label: '2026-12-21_213005',
    title: 'Sample chapter two',
    copied: 1_700_000_000,
    bytes: 0,
  })

  test('a copy made before an online game is named by the date of its folder, and is imported as the others', async () => {
    const { user, t } = await openSetup({ commands: { findSaves: () => Promise.resolve([...SOURCES, ONLINE]) } })
    // This PC's own time, as the folder's name has it: never the date of the save in it, which is another one.
    const radio = await waitFor(() => within(card()).getByRole('radio', { name: /^Mon, Dec 21.*09:30/ }))
    const row = radio.closest('label') as HTMLElement
    expect(row.querySelector('.where')).toHaveTextContent('Before an online game · Sample chapter two')
    expect(row.textContent?.match(/\d\d:\d\d/g)).toHaveLength(1)
    await user.click(radio)
    await user.click(within(card()).getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(t.calls.importSaves?.[0]?.[0]).toBe(ONLINE.savesDir))
  })

  /** What the game keeps at the most: eighteen, here one a day, given in no order. */
  const EIGHTEEN = Array.from({ length: 18 }, (_, at) => ((at * 7) % 18) + 1).map((day) => ({
    ...ONLINE,
    savesDir: `C:\\Mandy\\data\\7952987A\\online\\saves-2026-12-${String(day).padStart(2, '0')}_213005`,
    label: `2026-12-${String(day).padStart(2, '0')}_213005`,
  }))

  test('of many copies the five latest show, the older ones on demand; the other sources are never hidden', async () => {
    const { user } = await openSetup({ commands: { findSaves: () => Promise.resolve([...EIGHTEEN, ...SOURCES]) } })
    const more = await waitFor(() => within(card()).getByRole('button', { name: 'Show 13 older copies' }))
    const days = () =>
      within(card())
        .getAllByRole('radio')
        .map((radio) => /Dec (\d+)/.exec(radio.closest('label')?.querySelector('.name')?.textContent ?? '')?.[1])
        .filter(Boolean)
        .map(Number)
    expect(days()).toEqual([18, 17, 16, 15, 14])
    expect(within(card()).getAllByRole('radio')).toHaveLength(5 + SOURCES.length)

    await user.click(more)
    expect(days()).toEqual(Array.from({ length: 18 }, (_, at) => 18 - at))
    expect(more).toHaveAttribute('aria-expanded', 'true')
    // One of the old ones is chosen: it stays in sight once they are folded again.
    await user.click(within(card()).getByRole('radio', { name: /Dec 3,/ }))
    await user.click(within(card()).getByRole('button', { name: 'Hide the older copies' }))
    expect(days()).toEqual([18, 17, 16, 15, 14, 3])
    expect(within(card()).getByRole('radio', { name: /Dec 3,/ })).toBeChecked()
  })

  test('with few copies there is nothing to unfold', async () => {
    await openSetup({ commands: { findSaves: () => Promise.resolve([...EIGHTEEN.slice(0, 5), ...SOURCES]) } })
    await waitFor(() => expect(within(card()).getAllByRole('radio')).toHaveLength(5 + SOURCES.length))
    expect(within(card()).queryByRole('button', { name: /older cop/ })).toBeNull()
  })

  test('what the import answers is in the player’s language: where the old saves are, or why it was refused', async () => {
    let next: SavesAnswer = {
      code: 'imported',
      folder: 'C:\\Mandy\\7952987A\\saves-backup-1',
      listed: true,
      detail: null,
    }
    const { user, t } = await openSetup({
      commands: { findSaves: () => Promise.resolve([ONLINE]), importSaves: () => Promise.resolve(next) },
    })
    i18n.setLang('fr')
    const list = await waitFor(() => document.querySelector<HTMLElement>('.saves .list')!)
    await user.click(within(list).getByRole('radio'))
    await user.click(screen.getByRole('button', { name: 'Importer' }))
    const said = await screen.findByText(/^Sauvegardes importées\. Celles que tu avais sont gardées dans /)
    expect(said).toHaveTextContent('saves-backup-1')
    expect(said).not.toHaveClass('failed')
    next = { code: 'gameRuns', folder: null, listed: true, detail: null }
    await user.click(screen.getByRole('button', { name: 'Importer' }))
    expect(await screen.findByText(/^Ferme d’abord le jeu/)).toHaveClass('failed')
    expect(t.calls.importSaves).toHaveLength(2)
  })

  test('the row chosen is the one Import copies', async () => {
    const { user, t } = await openSetup({ commands: { findSaves: () => Promise.resolve(SOURCES) } })
    const list = await waitFor(() => within(card()).getByRole('radiogroup', { name: 'Saves found' }))
    await user.click(within(list).getByRole('radio', { name: /Mandy 1\.5/ }))
    const imp = vi.spyOn(stores.saves, 'import')
    await user.click(within(card()).getByRole('button', { name: 'Import' }))
    expect(imp).toHaveBeenCalledExactlyOnceWith('C:\\Local\\Leonida\\d3d12\\data\\7952987A\\saves')
    await waitFor(() => expect(t.calls.importSaves).toHaveLength(1))
    expect(t.calls.importSaves?.[0]?.[0]).toBe('C:\\Local\\Leonida\\d3d12\\data\\7952987A\\saves')
    await waitFor(() =>
      expect(card()).toHaveTextContent(/Saves imported\. The ones you had are kept in .*saves-backup-/),
    )
    // Looked again afterwards: Mandy's previous saves are now a copy to list.
    await waitFor(() => expect(t.calls.findSaves?.length).toBeGreaterThanOrEqual(2))
  })

  const BEFORE = source({
    savesDir: 'D:\\Mandy 2.1\\data\\7952987A\\saves',
    kind: 'before',
    label: 'Games\\Mandy 2.1',
    dataDir: 'D:\\Mandy 2.1\\data',
  })
  const use = () => within(card()).queryByRole('button', { name: 'Use this folder' })

  test('a folder Mandy used before can be used again: asked once more, and only the setting changes', async () => {
    const { user, t } = await openSetup({ commands: { findSaves: () => Promise.resolve([BEFORE, ...SOURCES]) } })
    const old = stores.settings.config.paths.dataDir
    const list = await waitFor(() => within(card()).getByRole('radiogroup', { name: 'Saves found' }))
    // Another program's folder can only be copied from.
    await user.click(within(list).getByRole('radio', { name: /^Another port/ }))
    expect(use()).not.toBeInTheDocument()
    await user.click(within(list).getByRole('radio', { name: /^Used before: Mandy 2\.1/ }))
    await user.click(use()!)
    const asked = within(card()).getByTestId('saves-use')
    expect(asked).toHaveTextContent('D:\\Mandy 2.1\\data')
    expect(asked).toHaveTextContent(`what is in ${old} stays there`)
    // Canceled: nothing happened.
    await user.click(within(asked).getByRole('button', { name: 'Cancel' }))
    expect(t.calls.usableSaveFolder).toBeUndefined()
    await user.click(use()!)
    await user.click(within(within(card()).getByTestId('saves-use')).getByRole('button', { name: 'Use this folder' }))
    await waitFor(() => expect(stores.settings.config.paths.dataDir).toBe('D:\\Mandy 2.1\\data'))
    expect(t.calls.usableSaveFolder).toEqual([[BEFORE.savesDir, old]])
    expect(t.calls.importSaves).toBeUndefined()
    await waitFor(() => expect(card()).toHaveTextContent('Mandy now uses D:\\Mandy 2.1\\data.'))
    await waitFor(() => expect(t.calls.findSaves?.at(-1)?.[0]).toBe('D:\\Mandy 2.1\\data'))
  })

  test('while the game runs, nothing is imported nor used', async () => {
    const { user, t } = await openSetup({ commands: { findSaves: () => Promise.resolve([BEFORE]) } })
    const list = await waitFor(() => within(card()).getByRole('radiogroup', { name: 'Saves found' }))
    await user.click(within(list).getByRole('radio', { name: /^Used before/ }))
    expect(within(card()).getByRole('button', { name: 'Import' })).toBeEnabled()
    t.emit.status(processStatus({ message: 'Starting Play' }))
    await waitFor(() => expect(within(card()).getByRole('button', { name: 'Import' })).toBeDisabled())
    expect(use()).toBeDisabled()
    expect(card()).toHaveTextContent('Close the game first: it is using its saves.')
  })

  test('the save in use is on top in green, and the source holding the same save is tagged', async () => {
    const same = source({
      savesDir: 'C:\\Docs\\Leonida-old\\data-dada\\7952987A\\saves',
      label: 'Leonida-old\\data-dada',
      title: 'Sample chapter two',
      current: true,
    })
    await openSetup({
      commands: {
        findSaves: () => Promise.resolve([same, ...SOURCES]),
        currentSave: () =>
          Promise.resolve({ slots: 1, newest: 1_765_000_000, title: 'Sample chapter two', auto: false }),
      },
    })
    const now = await waitFor(() => within(card()).getByTestId('saves-current'))
    expect(now).toHaveTextContent(/^Current: Sample chapter two · /)
    const list = within(card()).getByRole('radiogroup', { name: 'Saves found' })
    const tagged = [...list.querySelectorAll('label')].filter((row) => row.querySelector('.tag'))
    expect(tagged).toHaveLength(1)
    expect(tagged[0]).toHaveTextContent(/^Sample chapter two\s*current/)
    expect(tagged[0]).toHaveTextContent('data-dada')
  })

  test('without a save of its own, the top line says no game is in progress', async () => {
    await openSetup({
      commands: {
        findSaves: () => Promise.resolve(SOURCES),
        currentSave: () => Promise.resolve({ slots: 0, newest: 0, title: null, auto: false }),
      },
    })
    await waitFor(() => expect(within(card()).getByTestId('saves-current')).toHaveTextContent('No game in progress'))
    expect(card().querySelectorAll('.tag')).toHaveLength(0)
  })

  test('after an import, the line and the tags follow the new search', async () => {
    let imported = false
    const { user } = await openSetup({
      commands: {
        findSaves: () => Promise.resolve(SOURCES.map((s, i) => ({ ...s, current: imported && i === 1 }))),
        currentSave: () =>
          Promise.resolve(
            imported
              ? { slots: 2, newest: 1_765_000_000, title: 'Sample chapter one', auto: false }
              : { slots: 0, newest: 0, title: null, auto: false },
          ),
        importSaves: () => {
          imported = true
          return Promise.resolve({ code: 'imported' as const, folder: null, listed: true, detail: null })
        },
      },
    })
    await waitFor(() => expect(within(card()).getByTestId('saves-current')).toHaveTextContent('No game in progress'))
    await user.click(within(card()).getByRole('radio', { name: /^Sample chapter one/ }))
    await user.click(within(card()).getByRole('button', { name: 'Import' }))
    await waitFor(() =>
      expect(within(card()).getByTestId('saves-current')).toHaveTextContent(/^Current: Sample chapter one · /),
    )
    expect(
      within(card())
        .getByRole('radio', { name: /^Sample chapter one/ })
        .closest('label')
        ?.querySelector('.tag'),
    ).not.toBeNull()
  })

  test('the card comes right under This PC, before the help and the game files, while nothing is wrong', async () => {
    await openSetup({ checks: [GPU], commands: { findSaves: () => Promise.resolve(SOURCES) } })
    const titles = [...document.querySelectorAll('.side section h3')].map((h) => h.textContent)
    expect(titles.indexOf('Import saves?')).toBe(1)
    expect(titles.indexOf('Import saves?')).toBeLessThan(titles.indexOf('Game files'))
  })

  test('when something is to fix, the help comes before it', async () => {
    await openSetup({ commands: { findSaves: () => Promise.resolve(SOURCES) } })
    const titles = [...document.querySelectorAll('.side section h3')].map((h) => h.textContent)
    expect(titles.indexOf('Something wrong?')).toBe(1)
    expect(titles.indexOf('Import saves?')).toBe(2)
  })

  test('with nothing found it says so', async () => {
    await openSetup({ commands: { findSaves: () => Promise.resolve([]) } })
    await waitFor(() => expect(card()).toHaveTextContent('No saves found on this PC'))
    expect(within(card()).getByRole('button', { name: 'Import' })).toBeDisabled()
  })

  test('Pick a folder asks for a folder, looks in it too and chooses what it holds', async () => {
    const pickFolder = vi.fn().mockResolvedValue('E:\\Elsewhere')
    const chosen = source({ savesDir: 'E:\\Elsewhere\\data\\7952987A\\saves', kind: 'chosen', label: 'Elsewhere' })
    const { user, t } = await openSetup({
      commands: { findSaves: (_data, _game, extra) => Promise.resolve(extra ? [chosen] : []) },
      dialogs: { pickFolder },
    })
    await user.click(screen.getByRole('button', { name: 'Pick a folder…' }))
    expect(pickFolder).toHaveBeenCalledTimes(1)
    await waitFor(() => expect(t.calls.findSaves?.at(-1)?.[2]).toBe('E:\\Elsewhere'))
    await waitFor(() => expect(within(card()).getByRole('radio', { name: /^Elsewhere/ })).toBeChecked())
    await user.click(within(card()).getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(t.calls.importSaves?.[0]?.[0]).toBe('E:\\Elsewhere\\data\\7952987A\\saves'))
  })

  test('a copy picked itself is the one chosen, under its own name', async () => {
    const { user } = await openSetup({
      commands: { findSaves: (_data, _game, extra) => Promise.resolve(extra ? [...SOURCES, ONLINE] : SOURCES) },
      dialogs: { pickFolder: vi.fn().mockResolvedValue(ONLINE.savesDir) },
    })
    await user.click(screen.getByRole('button', { name: 'Pick a folder…' }))
    await waitFor(() => expect(within(card()).getByRole('radio', { name: /^Mon, Dec 21/ })).toBeChecked())
  })

  /** Picks folders one after the other, with `found` in the list whatever is picked. */
  async function picking(found: SaveSource[]) {
    const pickFolder = vi.fn<() => Promise<string | null>>()
    const { user } = await openSetup({ commands: { findSaves: () => Promise.resolve(found) }, dialogs: { pickFolder } })
    return async (folder: string) => {
      pickFolder.mockResolvedValueOnce(folder)
      await user.click(screen.getByRole('button', { name: 'Pick a folder…' }))
      return waitFor(() => {
        const said = card().querySelector('[role="status"]')?.textContent ?? ''
        const chosen = within(card()).queryAllByRole('radio', { checked: true })[0]
        expect(said !== '' || chosen !== undefined).toBe(true)
        return said || (chosen as HTMLInputElement).value
      })
    }
  }

  test('a folder that gives nothing says why', async () => {
    const pick = await picking(SOURCES)
    expect(await pick('E:\\Pictures')).toMatch(/^Nothing to import in E:\\Pictures: pick a folder/)
    const own = stores.settings.config.paths.dataDir
    for (const folder of [own, `${own}\\7952987A`, `${own}\\7952987A\\saves`, own.replace(/\\data$/i, '')]) {
      expect(await pick(folder), folder).toBe("These are Mandy's own saves already.")
    }
    // A copy of before an online game that lost its name, or is half made: it is no save Mandy uses.
    for (const name of ['before the bank', 'saves-2026-12-21_213005.new']) {
      expect(await pick(`${own}\\7952987A\\online\\${name}`)).toMatch(
        /^This folder does not have the name of a whole copy/,
      )
    }
    expect(await pick('E:\\USB\\saves-2026-12-21_213005.new')).toMatch(
      /^This folder does not have the name of a whole copy/,
    )
    // A whole one with no save of the story in it, and a folder of another program's that has the same name.
    for (const folder of [
      `${own}\\7952987A\\online\\saves-2026-12-21_213005`,
      'E:\\online\\maps',
      `${own}\\7952987A\\logs`,
    ]) {
      expect(await pick(folder), folder).toMatch(/^Nothing to import in /)
    }
  })

  test('a folder whose saves are in the list already: the only one is chosen, of several it says so', async () => {
    const pick = await picking(SOURCES)
    expect(await pick('C:\\Local\\Leonida\\d3d12')).toBe('C:\\Local\\Leonida\\d3d12\\data\\7952987A\\saves')
    // A whole drive, written with its backslash.
    expect(await pick('C:\\')).toBe('The saves found in C:\\ are in the list already: tick the one you want.')
    expect(await pick('D:\\')).toMatch(/^Nothing to import in D:\\: /)
  })

  test('a folder dialog that is dismissed changes nothing', async () => {
    const pickFolder = vi.fn().mockResolvedValue(null)
    const { user, t } = await openSetup({ commands: { findSaves: () => Promise.resolve([]) }, dialogs: { pickFolder } })
    await waitFor(() => expect(t.calls.findSaves).toHaveLength(1))
    await user.click(screen.getByRole('button', { name: 'Pick a folder…' }))
    expect(t.calls.findSaves).toHaveLength(1)
  })
})

describe('the Shaders row after a Compile only', () => {
  test('shows the count that compile made and how long it took, not an older record’s', async () => {
    const preparedFor = {
      exeSha256: 'b'.repeat(64),
      gpu: 'Sample GPU',
      driver: '999.99',
      cacheDir: 'C:\\Example',
      direct3d: '',
    }
    // An older record (a smaller list, an earlier first preparation), then what the backend records at the compile's end.
    let record: LauncherStats = { known: 2345, ready: 2345, lastFullPrecompileSecs: 1000, preparedFor: null }
    let state: PrepareState = 'not_prepared'
    const { t } = await openSetup({
      checks: ALL_OK,
      commands: {
        prepareStatus: () => Promise.resolve({ state }),
        launcherStats: () => Promise.resolve(record),
      },
    })
    await waitFor(() => expect(row('Shaders')).toHaveTextContent('Not compiled yet'))
    t.emit.status(processStatus({ kind: 'shaders', message: 'Starting Prepare Shaders' }))
    record = { known: 61234, ready: 61234, lastFullPrecompileSecs: 845, preparedFor }
    state = 'prepared'
    t.emit.stats(record)
    t.emit.status(processStatus({ kind: 'shaders', active: false, message: 'Prepare Shaders finished' }))
    await waitFor(() => expect(row('Shaders')).toHaveTextContent('All ready (61,234)'))
    expect(row('Shaders')).toHaveAttribute('title', 'First preparation took 14 min 5 sec')
    expect(row('Shaders')).not.toHaveTextContent('2,345')
  })
})
