import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test } from 'vitest'
import type { Config } from '../lib/backend/types'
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

async function start(config: Partial<Config>) {
  const handle = testBackend({
    bootstrap: (boot) => ({ ...boot, config: { ...boot.config, shortcutsAsked: true, savesOffered: true, ...config } }),
  })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  return handle
}

const notice = () => (screen.queryByText('HDR is now off')?.closest('[data-notice]') ?? null) as HTMLElement | null

describe('HDR on in the launcher and off in F1, before they were one setting', () => {
  test('the start says that it is off, and leads to its switch; then it is not said again', async () => {
    const handle = await start({ hdrLeftOff: true })
    await waitFor(() => expect(notice()).toBeInTheDocument())
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'Settings' }))
    expect(notice()).not.toBeInTheDocument()
    expect(await screen.findByRole('switch', { name: 'HDR' })).toBeInTheDocument()
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).not.toHaveProperty('hdrLeftOff'))
  })

  test('closed, it is not said again either', async () => {
    const handle = await start({ hdrLeftOff: true })
    await waitFor(() => expect(notice()).toBeInTheDocument())
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'Dismiss' }))
    await waitFor(() => expect(handle.calls.saveConfig?.at(-1)?.[0]).not.toHaveProperty('hdrLeftOff'))
  })

  test('nobody else hears of it', async () => {
    await start({})
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
  })
})
