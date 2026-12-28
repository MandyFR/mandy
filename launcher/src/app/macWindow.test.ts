import { cleanup, render, screen, waitFor } from '@testing-library/svelte'
import { beforeEach, expect, test, vi } from 'vitest'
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

test('a Mac’s window has the buttons macOS gives it, at the left, and none of ours', async () => {
  const ours = (): number =>
    ['Minimize', 'Maximize', 'Close'].filter((name) => screen.queryByRole('button', { name }) !== null).length
  await start('ready')
  expect(ours()).toBe(3)
  expect(document.querySelector('header.top')).not.toHaveClass('mac')
  cleanup()
  const agent = vi
    .spyOn(navigator, 'userAgent', 'get')
    .mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
  try {
    await start('ready')
    expect(ours()).toBe(0)
    // The bar begins beside them.
    expect(document.querySelector('header.top')).toHaveClass('mac')
  } finally {
    agent.mockRestore()
  }
})
