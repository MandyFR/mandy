import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../lib/i18n/index.svelte'
import type { Config, SelfInstallStatus } from '../lib/backend/types'
import { testBackend, type TestBackendOptions } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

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

const DEFAULT_DIR = 'C:\\Mandy'

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => vi.restoreAllMocks())

function status(state: SelfInstallStatus['state'], mode: SelfInstallStatus['mode'] = null): SelfInstallStatus {
  return {
    state,
    mode,
    defaultDir: DEFAULT_DIR,
    currentDir: 'C:\\Users\\Player\\Downloads\\mandy-win64',
    drives: [
      { root: 'C:\\', freeBytes: 40 * 2 ** 30, totalBytes: 500 * 2 ** 30 },
      { root: 'D:\\', freeBytes: 900 * 2 ** 30, totalBytes: 2000 * 2 ** 30 },
    ],
    lowSpaceBytes: 1e9,
  }
}

/** The app on a test backend whose bootstrap says `selfInstall`, with the shortcuts question not answered yet. */
async function start(selfInstall: SelfInstallStatus | undefined, options: TestBackendOptions = {}) {
  const handle = testBackend({
    ...options,
    bootstrap: (boot) => {
      const config: Config = { ...boot.config, shortcutsAsked: false }
      return { ...boot, config, selfInstall }
    },
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return handle
}

const installBox = () => screen.queryByRole('dialog', { name: 'Where should Mandy live?' })
const shortcutsBox = () => screen.queryByRole('dialog', { name: 'Shortcuts' })

describe('the first start’s install in Mandy’s own folder', () => {
  test('comes before the shortcuts question, with Install as the default and the default folder named', async () => {
    await start(status('offer', 'copy'))
    const box = installBox()
    expect(box).toHaveTextContent(
      `Mandy installs itself in ${DEFAULT_DIR} so updates and shortcuts don't depend on your Downloads folder.`,
    )
    expect(within(box!).getByRole('button', { name: 'Install' })).toHaveFocus()
    expect(within(box!).getByRole('button', { name: 'Choose another folder…' })).toBeInTheDocument()
    expect(within(box!).queryByRole('button', { name: /stay|here/i })).toBeNull()
    expect(shortcutsBox()).not.toBeInTheDocument()
    // Each fixed drive with its free space; the default's drive is the one chosen.
    const drives = within(box!).getByRole('group', { name: 'Drives' })
    expect(within(drives).getByRole('button', { name: /C:.*40 GiB free/ })).toHaveAttribute('aria-pressed', 'true')
    expect(within(drives).getByRole('button', { name: /D:.*900 GiB free/ })).toHaveAttribute('aria-pressed', 'false')
    expect(within(box!).queryByRole('status')).toBeNull()
  })

  test('a drive’s quick choice installs in Mandy on that drive', async () => {
    const handle = await start(status('offer', 'copy'))
    const user = userEvent.setup()
    await user.click(within(installBox()!).getByRole('button', { name: /D:/ }))
    await waitFor(() => expect(installBox()).toHaveTextContent('Mandy installs itself in D:\\Mandy so'))
    await user.click(within(installBox()!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([['D:\\Mandy']]))
  })

  test('little free space is a warning, and Install still works', async () => {
    const handle = await start(status('offer', 'copy'), {
      commands: {
        selfInstallTarget: (dir: string) => Promise.resolve({ dir: `${dir}\\Mandy`, freeBytes: 300 * 2 ** 20 }),
      },
    })
    const user = userEvent.setup()
    await user.click(within(installBox()!).getByRole('button', { name: 'Choose another folder…' }))
    expect(await within(installBox()!).findByRole('status')).toHaveTextContent('Only 300 MiB free on this drive')
    await user.click(within(installBox()!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([['C:\\Example\\Picked\\Mandy']]))
  })

  test('nothing is installed beside the exe while the box is up (no runtime package, no update check)', async () => {
    const handle = await start(status('offer', 'copy'))
    await new Promise((r) => setTimeout(r, 50))
    expect(handle.calls.installRuntimes).toBeUndefined()
    expect(handle.calls.checkUpdate).toBeUndefined()
  })

  test('Install calls the install command with the default folder', async () => {
    const handle = await start(status('offer', 'copy'))
    await userEvent.setup().click(within(installBox()!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([[DEFAULT_DIR]]))
  })

  test('another folder is checked by the backend, then Install goes there', async () => {
    const handle = await start(status('offer', 'download'), {
      commands: { selfInstallTarget: (dir: string) => Promise.resolve({ dir: `${dir}\\Mandy`, freeBytes: null }) },
    })
    const user = userEvent.setup()
    await user.click(within(installBox()!).getByRole('button', { name: 'Choose another folder…' }))
    await waitFor(() => expect(installBox()).toHaveTextContent('C:\\Example\\Picked\\Mandy'))
    await user.click(within(installBox()!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([['C:\\Example\\Picked\\Mandy']]))
  })

  test('a refused folder or a failed install is said in the box, which stays', async () => {
    await start(status('offer', 'copy'), {
      commands: {
        selfInstall: () => Promise.reject(new Error('Mandy cannot be installed in C:\\Program Files\\Mandy')),
      },
    })
    await userEvent.setup().click(within(installBox()!).getByRole('button', { name: 'Install' }))
    expect(await within(installBox()!).findByRole('alert')).toHaveTextContent('Program Files')
    expect(within(installBox()!).getByRole('button', { name: 'Install' })).toBeEnabled()
  })

  test('Later closes the box for this session; the launcher goes on where it is', async () => {
    const handle = await start(status('offer', 'copy'))
    expect(handle.calls.checkUpdate).toBeUndefined()
    await userEvent.setup().click(within(installBox()!).getByRole('button', { name: 'Later' }))
    expect(installBox()).not.toBeInTheDocument()
    expect(shortcutsBox()).toBeInTheDocument()
    expect(handle.calls.selfInstall).toBeUndefined()
    // What the start put off while the box was up runs now.
    await waitFor(() => expect(handle.calls.checkUpdate).toHaveLength(1))
  })

  test('the standalone exe whose release is gone says the latest is installed instead, in every language', async () => {
    let finish: () => void = () => {}
    const handle = await start(status('offer', 'download'), {
      commands: { selfInstall: () => new Promise<void>((resolve) => (finish = resolve)) },
    })
    await userEvent.setup().click(within(installBox()!).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toHaveLength(1))
    expect(within(installBox()!).queryByRole('status')).toBeNull()
    const fallback = { wanted: '2.0.5', latest: '2.0.6' }
    handle.emit.selfInstallProgress({ stage: 'fallback', message: '', bytes: 0, total: null, fallback })
    handle.emit.selfInstallProgress({ stage: 'downloading', message: 'Downloading Mandy v2.0.6…', bytes: 1, total: 4 })
    const said = await within(installBox()!).findByRole('status')
    expect(said).toHaveTextContent('Version 2.0.5 not found: installing the latest version, 2.0.6')
    expect(installBox()).toHaveTextContent('Downloading Mandy v2.0.6…')
    i18n.setLang('fr')
    await waitFor(() =>
      expect(said.textContent?.trim()).toBe(
        'Version 2.0.5 introuvable\u00a0: installation de la dernière version, 2.0.6',
      ),
    )
    finish()
  })

  test('the standalone exe has Install only: no Later', async () => {
    await start(status('offer', 'download'))
    expect(within(installBox()!).getByRole('button', { name: 'Install' })).toBeInTheDocument()
    expect(within(installBox()!).queryByRole('button', { name: 'Later' })).toBeNull()
  })

  test('the standalone exe saved in its install folder downloads into that folder, pre-chosen, without Later', async () => {
    const handle = await start({ ...status('offer', 'download'), currentDir: 'D:\\Games\\Mandy', inPlace: true })
    const box = installBox()!
    expect(box).toHaveTextContent('Mandy installs itself in D:\\Games\\Mandy so')
    expect(within(box).queryByRole('button', { name: 'Later' })).toBeNull()
    await userEvent.setup().click(within(box).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([['D:\\Games\\Mandy']]))
  })

  test('the standalone exe saved beside an older Mandy says it takes its place, and may wait', async () => {
    const handle = await start({
      ...status('offer', 'download'),
      currentDir: 'D:\\Games\\Mandy',
      inPlace: true,
      older: '2.1.4',
    })
    const box = installBox()!
    expect(box).toHaveTextContent('Mandy 2.1.4 is in D:\\Games\\Mandy: this version takes its place there.')
    expect(within(box).getByRole('button', { name: 'Later' })).toBeInTheDocument()
    await userEvent.setup().click(within(box).getByRole('button', { name: 'Install' }))
    await waitFor(() => expect(handle.calls.selfInstall).toEqual([['D:\\Games\\Mandy']]))
  })

  test('nothing appears when the exe is already installed: the shortcuts question comes', async () => {
    const handle = await start(status('installed'))
    expect(installBox()).not.toBeInTheDocument()
    expect(shortcutsBox()).toBeInTheDocument()
    expect(stores.selfInstall.shown).toBe(false)
    // Installed, the start goes on as before: the update is looked for.
    await waitFor(() => expect(handle.calls.checkUpdate).toHaveLength(1))
  })

  test('nothing appears with an older backend that does not say', async () => {
    await start(undefined)
    expect(installBox()).not.toBeInTheDocument()
    expect(shortcutsBox()).toBeInTheDocument()
  })

  test('run from inside a zip: extract it first, no install offered', async () => {
    const handle = await start(status('extractZip'))
    const box = screen.getByRole('dialog', { name: 'Extract the whole zip first' })
    expect(within(box).queryByRole('button', { name: 'Install' })).toBeNull()
    await userEvent.setup().click(within(box).getByRole('button', { name: 'Close Mandy' }))
    expect(handle.windowCalls.close).toBe(1)
    expect(handle.calls.selfInstall).toBeUndefined()
    expect(shortcutsBox()).not.toBeInTheDocument()
  })

  test('the start after an install says where Mandy is, or what to delete by hand', async () => {
    await start(status('installed'), {
      commands: {
        finishSelfInstall: () =>
          Promise.resolve({ installedDir: DEFAULT_DIR, leftover: 'C:\\Users\\Player\\Downloads\\mandy-win64' }),
      },
    })
    const alert = await screen.findByText('The old copy could not be removed')
    expect(alert.closest('[role]') ?? alert).toBeTruthy()
    expect(
      await screen.findByText(/The old copy in C:\\Users\\Player\\Downloads\\mandy-win64 can be deleted by hand/),
    ).toBeInTheDocument()
  })
})
