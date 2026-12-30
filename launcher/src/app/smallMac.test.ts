import { render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { ScenarioName } from '../lib/backend/mock/scenarios'
import { i18n } from '../lib/i18n/index.svelte'
import { testBackend } from '../lib/state/fixtures/testBackend'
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

async function start(scenario: ScenarioName) {
  const handle = testBackend({ scenario })
  const view = render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => void (stores = s) })
  await screen.findByRole('tablist')
  await waitFor(() => expect(stores.hardware.current).not.toBeNull())
  return { handle, view }
}

const play = () => document.querySelector<HTMLButtonElement>('button.play')!
const NAME = 'This Mac has 16 GB of memory: change this first'

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})
afterEach(() => vi.restoreAllMocks())

test('PLAY on a Mac with 16 GB says what to change before the game starts, and does it at one click', async () => {
  const user = userEvent.setup()
  const { handle } = await start('mac-small')
  await user.click(play())
  const box = await screen.findByRole('alertdialog', { name: NAME })
  expect(box).toHaveTextContent('Ray tracing → Off')
  expect(box).toHaveTextContent('Resolution → 1728 × 1080')
  expect(handle.calls.startProcess ?? []).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Change it and play' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
  expect(stores.settings.values).toMatchObject({ 'menu_style.ray_tracing': '0', resolution: '1728x1080' })
  expect(screen.queryByTestId('small-mac')).not.toBeInTheDocument()
})

test('only what is not as advised is named, and nothing is asked once all is', async () => {
  const user = userEvent.setup()
  const { handle } = await start('mac-small')
  stores.settings.setLaunch('resolution', 'default')
  await user.click(play())
  const box = await screen.findByRole('alertdialog', { name: NAME })
  expect(box).toHaveTextContent('Ray tracing → Off')
  expect(box).not.toHaveTextContent('Resolution')
  await user.keyboard('{Escape}')
  expect(screen.queryByTestId('small-mac')).not.toBeInTheDocument()
  expect(handle.calls.startProcess ?? []).toEqual([])
  stores.settings.setValue('menu_style.ray_tracing', '0')
  await user.click(play())
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
})

test('"Play as it is" starts and holds for good, until something else is not as advised', async () => {
  const user = userEvent.setup()
  const first = await start('mac-small')
  stores.settings.setLaunch('resolution', 'default')
  await user.click(play())
  await user.click(await screen.findByRole('button', { name: 'Play as it is' }))
  await waitFor(() => expect(first.handle.calls.startProcess).toHaveLength(1))
  expect(stores.settings.values['menu_style.ray_tracing']).toBeUndefined()
  first.view.unmount()

  const next = await start('mac-small')
  stores.settings.setLaunch('resolution', 'default')
  await user.click(play())
  await waitFor(() => expect(next.handle.calls.startProcess).toHaveLength(1))
  next.view.unmount()

  // The scenario's own size is too large: that was not said yet.
  await start('mac-small')
  await user.click(play())
  await screen.findByRole('alertdialog', { name: NAME })
})

test('a larger Mac is asked nothing', async () => {
  const user = userEvent.setup()
  const { handle } = await start('mac-hungry')
  await user.click(play())
  await screen.findByTestId('hungry')
  expect(screen.queryByTestId('small-mac')).not.toBeInTheDocument()
  expect(handle.calls.startProcess ?? []).toEqual([])
})
