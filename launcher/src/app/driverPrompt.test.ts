import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n, LANGS } from '../lib/i18n/index.svelte'
import type { SetupCheck, TeamMessage } from '../lib/backend/types'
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

const GPU: SetupCheck = { id: 'gpu', title: 'Graphics card', status: 'ok', detail: '', admin: false, reboot: false }
const OFFERED: SetupCheck = { ...GPU, id: 'bc250', status: 'bad', fix: 'Install the driver' }
const OURS: SetupCheck = { ...GPU, id: 'bc250_own', fix: 'Remove the driver' }

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})
afterEach(() => vi.restoreAllMocks())

const MESSAGE: TeamMessage = {
  id: 'sample-1',
  date: null,
  title: { en: 'A word' },
  text: { en: 'Hello.' },
  button: null,
}

let stores: Stores

/** The app on a PC whose checks are `now.checks`, which an install and a removal change as the backend's do. */
async function start(...checks: SetupCheck[]) {
  const now = { checks, message: null as TeamMessage | null }
  const handle = testBackend({
    commands: {
      teamMessage: () => Promise.resolve(now.message),
      pcChecks: () => Promise.resolve(now.checks),
      pcFix: (_config, id) => {
        now.checks = [GPU, id === 'bc250' ? OURS : OFFERED]
        return Promise.resolve('done')
      },
    },
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  await waitFor(() => expect(handle.calls.pcChecks).toBeDefined())
  return { now, handle, user: userEvent.setup(), fixes: () => (handle.calls.pcFix ?? []).map((args) => args[1]) }
}

const box = () => screen.queryByRole('alertdialog', { name: 'This PC has an ASRock BC-250' })
const button = (name: string) => within(box()!).getByRole('button', { name })

describe('the question about the driver of an ASRock BC-250', () => {
  test('says what is installed and what it risks, with the focus on the no', async () => {
    const { fixes } = await start(GPU, OFFERED)
    await waitFor(() => expect(box()).toBeInTheDocument())
    expect(box()).toHaveTextContent('you can remove it in PC Setup')
    expect(box()).toHaveAccessibleDescription(
      /Nobody has tried it on a real BC-250 yet.*can freeze.*Save your work first.*remove the driver in PC Setup before/,
    )
    expect(button('Not now')).toHaveFocus()
    expect(fixes()).toEqual([])
  })

  test('is not there on another card, nor where the driver is in place', async () => {
    await start(GPU, OURS)
    await new Promise((r) => setTimeout(r, 50))
    expect(box()).not.toBeInTheDocument()
  })

  test('a yes installs it once and says so on the page the player is on', async () => {
    const { user, fixes } = await start(GPU, OFFERED)
    await waitFor(() => expect(box()).toBeInTheDocument())
    await user.click(button('Install the driver'))
    expect(await screen.findByText('The driver is installed, for the game alone.')).toBeInTheDocument()
    expect(box()).not.toBeInTheDocument()
    expect(fixes()).toEqual(['bc250'])
  })

  test('after a no, PC Setup asks the same question again, and takes the driver away', async () => {
    const { user, fixes } = await start(GPU, OFFERED)
    await waitFor(() => expect(box()).toBeInTheDocument())
    await user.click(button('Not now'))
    expect(box()).not.toBeInTheDocument()
    await user.click(screen.getByRole('tab', { name: /PC Setup/ }))
    await user.click(await screen.findByRole('button', { name: 'Install the driver' }))
    expect(box()).toBeInTheDocument()
    expect(fixes()).toEqual([])
    await user.click(button('Install the driver'))
    await user.click(await screen.findByRole('button', { name: 'Remove the driver' }))
    expect(await screen.findByText(/The driver is removed/)).toBeInTheDocument()
    expect(fixes()).toEqual(['bc250', 'bc250_own'])
    // Taken away on purpose: not asked about by itself.
    expect(box()).not.toBeInTheDocument()
  })

  test('never takes the place of another question, nor its Enter: it waits until that one is gone', async () => {
    const { now, handle: backend, user, fixes } = await start(GPU)
    now.message = MESSAGE
    await stores.message.check()
    expect(await screen.findByTestId('team-message')).toBeInTheDocument()
    now.checks = [GPU, OFFERED]
    await stores.setup.refresh()
    expect(screen.getByTestId('team-message')).toBeInTheDocument()
    expect(box()).not.toBeInTheDocument()
    stores.message.close()
    await waitFor(() => expect(box()).toBeInTheDocument())
    // A zip held over the window is spoken of over it: it goes, unanswered, and comes back.
    backend.emit.files({ kind: 'over' })
    await waitFor(() => expect(box()).not.toBeInTheDocument())
    backend.emit.files({ kind: 'leave' })
    await waitFor(() => expect(box()).toBeInTheDocument())
    await user.keyboard('{Escape}')
    expect(box()).not.toBeInTheDocument()
    expect(stores.setup.asksDriver).toBe(false)
    expect(fixes()).toEqual([])
  })

  test('Tab stays in it', async () => {
    const { user } = await start(GPU, OFFERED)
    await waitFor(() => expect(box()).toBeInTheDocument())
    await user.tab()
    expect(button('Install the driver')).toHaveFocus()
    await user.tab()
    expect(button('Not now')).toHaveFocus()
  })

  test('comes by itself only when nothing runs, and from its button at once', async () => {
    const { now, handle: backend, user } = await start(GPU)
    backend.emit.status(processStatus({ message: 'Starting Play' }))
    await waitFor(() => expect(stores.run.active).toBe(true))
    now.checks = [GPU, OFFERED]
    await stores.setup.refresh()
    expect(box()).not.toBeInTheDocument()
    await user.click(screen.getByRole('tab', { name: /PC Setup/ }))
    await user.click(await screen.findByRole('button', { name: 'Install the driver' }))
    expect(box()).toBeInTheDocument()
  })

  test('has its words in every language', async () => {
    await start(GPU, OFFERED)
    await waitFor(() => expect(box()).toBeInTheDocument())
    const said = new Set<string>()
    for (const lang of LANGS) {
      i18n.setLang(lang)
      await waitFor(() => expect(said).not.toContain(screen.getByTestId('driver-prompt').textContent))
      said.add(screen.getByTestId('driver-prompt').textContent)
      expect(screen.getByTestId('driver-prompt')).not.toHaveTextContent('driver.ask')
    }
    expect(said.size).toBe(LANGS.length)
  })
})
