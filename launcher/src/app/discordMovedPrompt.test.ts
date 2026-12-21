import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type { Config, SelfInstallStatus } from '../lib/backend/types'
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

const INSTALL: SelfInstallStatus = {
  state: 'offer',
  mode: 'copy',
  defaultDir: 'C:\\Mandy',
  currentDir: 'C:\\Users\\Player\\Downloads\\mandy-win64',
  drives: [],
  lowSpaceBytes: 1e9,
}

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => vi.restoreAllMocks())

/** The app with a config as an older launcher saved it (no `discordMovedSeen`), changed by `config`. */
async function start(config: Partial<Config> = {}, options: TestBackendOptions = {}, selfInstall?: SelfInstallStatus) {
  const handle = testBackend({
    ...options,
    bootstrap: (boot) => {
      const older: Partial<Config> = { ...boot.config }
      delete older.discordMovedSeen
      return { ...boot, config: { ...older, ...config } as Config, selfInstall }
    },
  })
  const app = render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return { ...handle, unmount: app.unmount }
}

const box = () => screen.queryByRole('dialog', { name: "Mandy's Discord has changed" })
const button = (name: string) => within(box()!).getByRole('button', { name })

describe('the window that says Mandy’s Discord has changed', () => {
  test('is shown with an older config, and says where Mandy is now', async () => {
    await start()
    expect(box()).toHaveTextContent('Our new Discord is open, and it is the only official one.')
    expect(box()).toHaveTextContent('download Mandy only from this launcher or from our GitHub page')
    expect(button('Join the new Discord')).toHaveFocus()
  })

  test('Got it closes it, the choice is saved, and the next start does not show it', async () => {
    const handle = await start()
    await userEvent.setup().click(button('Got it'))
    expect(box()).not.toBeInTheDocument()
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ discordMovedSeen: true }))
    expect(handle.calls.openLink).toBeUndefined()
    const saved = handle.calls.saveConfig!.at(-1)![0] as Config
    handle.unmount()
    await start(saved)
    expect(box()).not.toBeInTheDocument()
  })

  test('Escape closes it for good too', async () => {
    const handle = await start()
    await userEvent.setup().keyboard('{Escape}')
    expect(box()).not.toBeInTheDocument()
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ discordMovedSeen: true }))
  })

  test('Join opens the Discord link and leaves the window there', async () => {
    const handle = await start()
    await userEvent.setup().click(button('Join the new Discord'))
    expect(handle.calls.openLink).toEqual([['discord']])
    expect(box()).toBeInTheDocument()
    expect(stores.settings.config.discordMovedSeen).not.toBe(true)
  })

  test('Tab stays inside, both ways', async () => {
    await start()
    const user = userEvent.setup()
    await user.tab()
    expect(button('Got it')).toHaveFocus()
    await user.tab()
    expect(button('Join the new Discord')).toHaveFocus()
    await user.tab({ shift: true })
    expect(button('Got it')).toHaveFocus()
    await user.tab({ shift: true })
    expect(button('Join the new Discord')).toHaveFocus()
    ;(document.activeElement as HTMLElement).blur()
    await user.tab()
    expect(box()).toContainElement(document.activeElement as HTMLElement)
  })

  test('waits behind the install box', async () => {
    await start({}, {}, INSTALL)
    expect(screen.getByRole('dialog', { name: 'Where should Mandy live?' })).toBeInTheDocument()
    expect(box()).not.toBeInTheDocument()
    // Escape there is not an answer to a window that is not shown.
    await userEvent.setup().keyboard('{Escape}')
    expect(stores.settings.config.discordMovedSeen).not.toBe(true)
  })

  test('comes after the shortcuts question', async () => {
    await start({ shortcutsAsked: false })
    expect(box()).not.toBeInTheDocument()
    await userEvent
      .setup()
      .click(within(screen.getByRole('dialog', { name: 'Shortcuts' })).getByRole('button', { name: 'No' }))
    expect(box()).toBeInTheDocument()
  })

  test('is never over an update being installed', async () => {
    await start(
      { shortcutsAsked: false },
      { scenario: 'update-ready', commands: { installUpdate: () => new Promise(() => {}) } },
    )
    await waitFor(() => expect(stores.update.state.kind).toBe('available'))
    void stores.update.install()
    flushSync()
    expect(stores.update.state.kind).toBe('installing')
    stores.settings.markShortcutsAsked()
    flushSync()
    expect(box()).not.toBeInTheDocument()
  })
})
