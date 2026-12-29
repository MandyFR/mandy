import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import type { ScenarioName } from '../lib/backend/mock/scenarios'
import { i18n } from '../lib/i18n/index.svelte'
import { processStatus, testBackend } from '../lib/state/fixtures/testBackend'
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

/** The app on a made-up PC, on PLAY. */
async function start(scenario: ScenarioName) {
  const t = testBackend({ scenario })
  render(App, { backend: t.backend, motionEnv: env, onready: (s: Stores) => void (stores = s) })
  await screen.findByRole('tablist')
  await waitFor(() => expect(stores.hardware.current).not.toBeNull())
  return t
}

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})

describe('the choice of the engine on PLAY', () => {
  test('is not there where the native engine is not', async () => {
    await start('ready')
    expect(screen.queryByTestId('engine-choice')).toBeNull()
  })

  test('is not there where the last update left it out, and the page says why; elsewhere nothing is said', async () => {
    await start('native-left-out')
    expect(await screen.findByTestId('native-left-out')).toHaveTextContent('most often because of an antivirus')
    expect(screen.queryByTestId('engine-choice')).toBeNull()
  })

  test('is not there where its program was taken after the install, and the page says so', async () => {
    await start('native-gone')
    expect(await screen.findByTestId('native-gone')).toHaveTextContent('leonida-native.exe is no longer')
    expect(screen.queryByTestId('native-left-out')).toBeNull()
    expect(screen.queryByTestId('engine-choice')).toBeNull()
  })

  test('is not there while Windows holds one of its files, and the page says what to do', async () => {
    await start('native-held')
    expect(await screen.findByTestId('native-held')).toHaveTextContent('restart the launcher')
    expect(screen.queryByTestId('native-gone')).toBeNull()
  })

  test('is the usual engine first; the native one asks, with how far it is, its cost and where the saves are', async () => {
    const user = userEvent.setup()
    await start('native-offered')
    const choice = await screen.findByTestId('engine-choice')
    const native = within(choice).getByRole('radio', { name: 'Native (experimental)' })
    expect(within(choice).getByRole('radio', { name: 'Stable' })).toBeChecked()
    expect(screen.queryByTestId('native-left-out')).toBeNull()
    await user.click(native)
    const box = await screen.findByRole('dialog')
    expect(box).toHaveTextContent('It is still experimental')
    expect(box).toHaveTextContent('11 GB free')
    expect(box).toHaveTextContent('C:\\Example\\Data\\7952987A\\saves-before-native')
    expect(stores.engine.native).toBe(false)
    expect(screen.queryByTestId('native-badge')).toBeNull()
    await user.click(within(box).getByRole('button', { name: 'Stay on Stable' }))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(stores.engine.native).toBe(false)
    await user.click(native)
    await user.click(await screen.findByRole('button', { name: 'Switch to native' }))
    expect(stores.engine.native).toBe(true)
    // The whole window says so.
    expect(screen.getByTestId('native-aura')).toBeInTheDocument()
    expect(screen.getByTestId('native-badge')).toHaveTextContent('Native (experimental)')
    expect(document.querySelector('button.play')).toHaveClass('native')
    expect(native).toBeChecked()
    expect(choice).toHaveTextContent('better with every version')
  })
})

describe('a game with the native engine chosen', () => {
  test('played by the usual one says why, once, with the way not to try again', async () => {
    const user = userEvent.setup()
    const t = await start('native-ready')
    const status = processStatus({ kind: 'play', message: 'Game running', nativeUnused: 'the game is running already' })
    t.emit.status(status)
    t.emit.status({ ...status, message: '@pipelines 3', done: 1, total: 9 })
    await screen.findByText('This game starts with the stable engine')
    expect(stores.notices.items.filter((n) => n.key === 'run.native_unused')).toHaveLength(1)
    expect(screen.getByText('The game is running already.')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Back to Stable' }))
    expect(stores.engine.native).toBe(false)
    expect(screen.queryByText('This game starts with the stable engine')).toBeNull()
  })

  test('that ended badly is told as the native engine’s', async () => {
    const t = await start('native-ready')
    t.emit.status(processStatus({ kind: 'play', message: 'Game running' }))
    t.emit.status(
      processStatus({ kind: 'play', active: false, failed: true, reason: 'fail_fast', message: 'x', native: true }),
    )
    await screen.findByText('The native engine crashed')
    expect(screen.getByRole('button', { name: 'Back to Stable' })).toBeInTheDocument()
  })
})

/** What says that the native engine is chosen: the word, and the light round the window. */
const marks = (): boolean[] => ['native-badge', 'native-aura'].map((id) => screen.queryByTestId(id) !== null)

test('a Mac, which has no other engine, does not say which one it is', async () => {
  const user = userEvent.setup()
  await start('native-ready')
  expect(marks()).toEqual([true, true])
  cleanup()
  const agent = vi
    .spyOn(navigator, 'userAgent', 'get')
    .mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
  try {
    await start('native-ready')
    expect(stores.engine.native).toBe(true)
    expect(marks()).toEqual([false, false])
    expect(screen.queryByText(/Native ·/)).toBeNull()
    await user.click(screen.getByRole('tab', { name: /^Settings/i }))
    await waitFor(() =>
      expect(screen.getByRole('tab', { name: /^Settings/i })).toHaveAttribute('aria-selected', 'true'),
    )
    expect(marks()).toEqual([false, false])
  } finally {
    agent.mockRestore()
  }
})

test('on a Mac its pipelines are compiled from PLAY’s line and from the setup page', async () => {
  const user = userEvent.setup()
  const agent = vi
    .spyOn(navigator, 'userAgent', 'get')
    .mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
  try {
    await start('native-first')
    expect(within(await screen.findByTestId('status-line')).getByRole('button', { name: 'Compile only' })).toBeEnabled()
    await user.click(screen.getByRole('tab', { name: /^Mac Setup/i }))
    expect(await screen.findByRole('button', { name: 'Compile now' })).toBeEnabled()
  } finally {
    agent.mockRestore()
  }
})

test('PC SETUP has no row for the usual engine’s shaders while the native one is chosen', async () => {
  const user = userEvent.setup()
  await start('native-first')
  await user.click(screen.getByRole('tab', { name: /^PC Setup/ }))
  await waitFor(() => expect(screen.getByRole('tab', { name: /^PC Setup/ })).toHaveAttribute('aria-selected', 'true'))
  expect(screen.queryByRole('button', { name: 'Compile now' })).toBeNull()
})
