import { render, screen, waitFor, within } from '@testing-library/svelte'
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

afterEach(() => vi.restoreAllMocks())

const onAMac = () =>
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')

test('SETTINGS draws the way of the picture on a Mac, and on no PC', async () => {
  const user = userEvent.setup()
  onAMac()
  await start('native-ready')
  stores.settings.setLaunch('resolution', '2304x1440')
  await user.click(screen.getByRole('tab', { name: /^Settings/i }))
  const card = await screen.findByTestId('picture-card')
  await waitFor(() => expect(card).toHaveTextContent('2304 × 1440'))
  expect(within(card).getByText('Computed by the game')).toBeInTheDocument()
})

test('SETTINGS has no such card on a PC', async () => {
  const user = userEvent.setup()
  await start('native-ready')
  await user.click(screen.getByRole('tab', { name: /^Settings/i }))
  await screen.findByTestId('memory-card')
  expect(screen.queryByTestId('picture-card')).toBeNull()
  expect(screen.queryByTestId('last-game')).toBeNull()
})
