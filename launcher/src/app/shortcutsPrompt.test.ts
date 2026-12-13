import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../lib/i18n/index.svelte'
import type { Config } from '../lib/backend/types'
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

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => vi.restoreAllMocks())

/** The app on a test backend whose config has (`asked`) or has not answered the shortcuts question yet. */
async function start(asked: boolean | undefined, options: TestBackendOptions = {}) {
  const handle = testBackend({
    ...options,
    bootstrap: (boot) => {
      const config: Partial<Config> = { ...boot.config }
      if (asked === undefined) delete config.shortcutsAsked
      else config.shortcutsAsked = asked
      return { ...boot, config: config as Config }
    },
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return handle
}

const prompt = () => screen.queryByRole('dialog', { name: 'Shortcuts' })

describe('the first start’s shortcuts question', () => {
  test('is asked when the config has not answered it, and not when it has', async () => {
    await start(false)
    expect(prompt()).toHaveTextContent('Create a shortcut on the Desktop and in the Start menu?')
    expect(within(prompt()!).getByRole('button', { name: 'Yes' })).toHaveFocus()
  })

  test('an older config without the field is asked once', async () => {
    await start(undefined)
    expect(prompt()).toBeInTheDocument()
    expect(stores.settings.config.shortcutsAsked).toBe(false)
  })

  test('is not asked again once answered', async () => {
    await start(true)
    expect(prompt()).not.toBeInTheDocument()
  })

  test('No saves the answer, makes no shortcut, and the question goes', async () => {
    const handle = await start(false)
    await userEvent.setup().click(within(prompt()!).getByRole('button', { name: 'No' }))
    expect(prompt()).not.toBeInTheDocument()
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ shortcutsAsked: true }))
    expect(handle.calls.createShortcuts).toBeUndefined()
  })

  test('Yes saves the answer and makes the shortcuts; the notice says they were made', async () => {
    const handle = await start(false)
    await userEvent.setup().click(within(prompt()!).getByRole('button', { name: 'Yes' }))
    expect(prompt()).not.toBeInTheDocument()
    await waitFor(() => expect(handle.calls.createShortcuts).toHaveLength(1))
    expect(handle.calls.saveConfig?.at(-1)?.[0]).toMatchObject({ shortcutsAsked: true })
    expect(await screen.findByText('Shortcuts created on the Desktop and in the Start menu')).toBeInTheDocument()
  })

  test('a failure is a notice, and the launcher goes on', async () => {
    await start(false, { commands: { createShortcuts: () => Promise.reject(new Error('Access is denied')) } })
    await userEvent.setup().click(within(prompt()!).getByRole('button', { name: 'Yes' }))
    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('The shortcuts could not be created')
    expect(alert).toHaveTextContent('Access is denied')
    expect(screen.getByRole('tablist')).toBeInTheDocument()
  })
})
