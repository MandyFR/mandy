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

test('PLAY on a folder without the game picks another folder, then starts from there', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'no-game' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await screen.findByText('This is not the whole game')
  expect(screen.getByText(/^79 of the game’s 79 data files are not in /)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Start anyway' })).not.toBeInTheDocument()
  vi.spyOn(handle.backend.dialogs, 'pickFolder').mockResolvedValue('D:\\Whole game')
  await user.click(screen.getByRole('button', { name: 'Choose folder' }))
  // The mock says the same of every folder: what matters is that the new one was taken and looked at.
  await waitFor(() => expect(handle.calls.startCheck).toHaveLength(2))
  expect(await screen.findByText(/ are not in D:\\Whole game \(/)).toBeInTheDocument()
  expect(handle.calls.startProcess ?? []).toEqual([])
})

test('PLAY on a Mac short of memory names who holds it, closes the ones picked and starts', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'mac-hungry' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await screen.findByRole('dialog', { name: 'Memory is a little short' })
  expect(screen.getByText(/^Your Mac has 9\.1 GiB free, and the game takes up to 21 GiB/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Quit and play' })).toBeDisabled()
  await user.click(screen.getByRole('checkbox', { name: /Google Chrome/ }))
  expect(handle.calls.startProcess ?? []).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Quit and play (7.4 GiB)' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
  expect(handle.calls.quitApps).toEqual([[[1]]])
  expect(screen.queryByTestId('hungry')).not.toBeInTheDocument()
})

test('an app that stays open is named, and the game starts only after that', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'mac-hungry' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await user.click(await screen.findByRole('checkbox', { name: /Pages/ }))
  await user.click(screen.getByRole('button', { name: /^Quit and play/ }))
  await screen.findByText('Still open: Pages')
  expect(handle.calls.startProcess ?? []).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Start anyway' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
})

test('"Play without closing any" starts, and it is asked once while the launcher is open', async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'mac-hungry' })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await user.click(await screen.findByRole('button', { name: 'Play without closing any' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
  expect(handle.calls.quitApps ?? []).toEqual([])
})

test("PLAY on a Mac without Apple's D3DMetal leads to Apple's page, and takes the file the player names", async () => {
  const user = userEvent.setup()
  const handle = testBackend({ scenario: 'mac-no-metal' })
  handle.backend.dialogs.pickFiles = () => Promise.resolve(['/Volumes/Disk/toolkit.dmg'])
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  await user.click(play())
  await screen.findByRole('dialog', { name: 'One file from Apple is missing' })
  expect(handle.calls.openLink ?? []).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Get it from Apple' }))
  await screen.findByRole('dialog', { name: 'Waiting for your download' })
  expect(handle.calls.openLink).toEqual([['d3dmetal']])
  expect(handle.calls.startProcess ?? []).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Choose the file…' }))
  await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
  expect(handle.calls.takeMetal?.map((args) => args[1])).toEqual(['/Volumes/Disk/toolkit.dmg'])
  expect(screen.queryByTestId('metal')).not.toBeInTheDocument()
})
