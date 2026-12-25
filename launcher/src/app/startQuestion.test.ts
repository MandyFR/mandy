import { render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { i18n } from '../lib/i18n/index.svelte'
import { testBackend } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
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

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => vi.restoreAllMocks())

const play = () => document.querySelector<HTMLButtonElement>('button.play')!

test('PLAY on a game folder with files missing asks first, and starts on "Start anyway"', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'files-missing' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await screen.findByText('Game files are missing')
  expect(screen.getByText(/^4 files are not in the game folder \(audio\.rpf, /)).toBeInTheDocument()
  expect(handle.calls.startProcess ?? []).toEqual([])
  expect(handle.calls.startCheck).toHaveLength(1)

  await user.click(screen.getByRole('button', { name: 'Start anyway' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
  expect(screen.queryByText('Game files are missing')).not.toBeInTheDocument()
})

test('PLAY with too little memory for the game offers PC Setup, and goes there', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'memory-short' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await screen.findByText('Windows may run out of memory')
  await user.click(screen.getByRole('button', { name: 'Open PC Setup' }))
  expect(screen.getByRole('tab', { name: /^PC Setup/ })).toHaveAttribute('aria-selected', 'true')
  expect(screen.queryByText('Windows may run out of memory')).not.toBeInTheDocument()
  expect(handle.calls.startProcess ?? []).toEqual([])
})
