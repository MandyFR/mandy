import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type { Config, SaveSource, SelfInstallStatus } from '../lib/backend/types'
import { i18n } from '../lib/i18n/index.svelte'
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

const FOUND: SaveSource = {
  savesDir: 'D:\\Old\\data\\7952987A\\saves',
  kind: 'folder',
  label: 'Old',
  slots: 2,
  newest: 1_765_000_000,
  copied: 0,
  bytes: 0,
  title: null,
  auto: false,
  current: false,
  dataDir: null,
}

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => vi.restoreAllMocks())

interface Start {
  own?: number
  found?: SaveSource[]
  config?: Partial<Config>
  selfInstall?: SelfInstallStatus
  options?: TestBackendOptions
}

/** The app with Mandy holding `own` story slots and the search finding `found`. */
async function start({ own = 0, found = [FOUND], config = {}, selfInstall, options = {} }: Start = {}) {
  const handle = testBackend({
    ...options,
    commands: {
      currentSave: () => Promise.resolve({ slots: own, newest: own ? 1_765_000_000 : 0, title: null, auto: false }),
      findSaves: () => Promise.resolve(found),
      ...options.commands,
    },
    bootstrap: (boot) => ({
      ...boot,
      config: { ...boot.config, shortcutsAsked: true, ...config },
      ...(selfInstall ? { selfInstall } : {}),
    }),
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return handle
}

const TITLE = 'Saves found on this PC: import them?'
const notice = () => (screen.queryByText(TITLE)?.closest('[data-notice]') ?? null) as HTMLElement | null

describe('the start’s offer to import saves', () => {
  test('Mandy has no story save and saves are found: the notice opens PC SETUP on the import card, once', async () => {
    const handle = await start()
    await waitFor(() => expect(notice()).toBeInTheDocument())
    const reveal = vi.spyOn(stores.saves, 'takeReveal')
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'Show saves' }))
    expect(notice()).not.toBeInTheDocument()
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Import saves?' })).toBeInTheDocument())
    expect(reveal).toHaveReturnedWith(true)
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ savesOffered: true }))
    expect(stores.settings.config.savesOffered).toBe(true)
  })

  test('closed, it is saved and not shown again', async () => {
    const handle = await start()
    await waitFor(() => expect(notice()).toBeInTheDocument())
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'Dismiss' }))
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ savesOffered: true }))
  })

  test('not shown once offered', async () => {
    const handle = await start({ config: { savesOffered: true } })
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
    expect(handle.calls.currentSave).toBeUndefined()
  })

  test('not shown when Mandy has story saves of its own', async () => {
    await start({ own: 3 })
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
  })

  test('not shown when nothing is found', async () => {
    const handle = await start({ found: [] })
    await waitFor(() => expect(handle.calls.findSaves).toBeDefined())
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
  })

  test('waits for the shortcuts question to be answered', async () => {
    const handle = await start({ config: { shortcutsAsked: false } })
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
    expect(handle.calls.currentSave).toBeUndefined()
    const prompt = screen.getByRole('dialog', { name: 'Shortcuts' })
    await userEvent.setup().click(within(prompt).getByRole('button', { name: 'No' }))
    await waitFor(() => expect(notice()).toBeInTheDocument())
  })

  test('never during the install box', async () => {
    const handle = await start({
      selfInstall: {
        state: 'offer',
        mode: 'copy',
        defaultDir: 'C:\\Mandy',
        currentDir: 'C:\\Users\\Player\\Downloads\\mandy-win64',
        drives: [{ root: 'C:\\', freeBytes: 40 * 2 ** 30, totalBytes: 500 * 2 ** 30 }],
        lowSpaceBytes: 1e9,
      },
    })
    await screen.findByRole('dialog', { name: 'Where should Mandy live?' })
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
    expect(handle.calls.currentSave).toBeUndefined()
  })
})
