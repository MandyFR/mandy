import { render, screen, waitFor } from '@testing-library/svelte'
import { beforeEach, expect, test } from 'vitest'
import type { Config, Paths } from '../lib/backend/types'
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
const GAME = 'D:\\Games\\GTA6'

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})

test('a first start is on screen while the game is looked for, and shows the folder found', async () => {
  let answer!: (paths: Paths | null) => void
  let asked!: Config
  const findGame = (config: Config) => {
    asked = config
    return new Promise<Paths | null>((resolve) => (answer = resolve))
  }
  const { backend } = testBackend({ scenario: 'first-run', commands: { findGame } })
  render(App, { backend, motionEnv: env })
  await screen.findByTestId('first-run')
  expect(screen.getByText(/^Looking for it on this PC… /)).toBeInTheDocument()
  // The player does not have to wait for it.
  expect(screen.getByRole('button', { name: 'Choose folder' })).toBeEnabled()
  answer({ ...asked.paths, gameDir: GAME })
  await screen.findByText(GAME)
  expect(screen.queryByText(/^Looking for it/)).not.toBeInTheDocument()
})

test('a search that finds nothing leaves the folder to choose', async () => {
  const { backend } = testBackend({ scenario: 'first-run' })
  render(App, { backend, motionEnv: env })
  await screen.findByText('The folder you copied from your Xbox')
  expect(screen.queryByText('The whole game was found')).not.toBeInTheDocument()
})

test('the whole game taken in the place of an incomplete folder is told', async () => {
  const findGame = (config: Config) => Promise.resolve({ ...config.paths, gameDir: GAME })
  const { backend } = testBackend({ commands: { findGame } })
  render(App, { backend, motionEnv: env })
  await waitFor(() => expect(screen.getByText('The whole game was found')).toBeInTheDocument())
  expect(screen.getByText(/^Mandy now uses D:\\Games\\GTA6: /)).toBeInTheDocument()
})
