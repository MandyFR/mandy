import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test } from 'vitest'
import type { Hardware } from '../lib/backend/types'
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

async function start(rebar: Hardware['rebar']) {
  const handle = testBackend({
    bootstrap: (boot) => ({ ...boot, config: { ...boot.config, shortcutsAsked: true } }),
    commands: { hardwareInfo: () => Promise.resolve({ ...card, rebar }) },
  })
  const view = render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  return view
}

const card: Hardware = { gpu: 'NVIDIA GeForce RTX 2070 SUPER', vendor: 0x10de, vramBytes: 8 * 2 ** 30, logicalCores: 12, os: 'Windows 11' }
const notice = (title: string) => (screen.queryByText(title)?.closest('[data-notice]') ?? null) as HTMLElement | null
const NEVER = 'Your card has no Resizable BAR'
const OFF = 'Resizable BAR is off'

describe('a card without Resizable BAR', () => {
  test('is told, with the word that the game runs, until it is closed; then not again', async () => {
    const first = await start('never')
    await waitFor(() => expect(notice(NEVER)).toBeInTheDocument())
    expect(notice(NEVER)).toHaveTextContent('The game runs on your PC all the same')
    await userEvent.setup().click(within(notice(NEVER)!).getByRole('button', { name: 'Dismiss' }))
    first.unmount()
    await start('never')
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice(NEVER)).not.toBeInTheDocument()
  })

  test('one that has it off is led to PC SETUP', async () => {
    await start('off')
    await waitFor(() => expect(notice(OFF)).toBeInTheDocument())
    await userEvent.setup().click(within(notice(OFF)!).getByRole('button', { name: 'PC Setup' }))
    expect(notice(OFF)).not.toBeInTheDocument()
    await waitFor(() => expect(screen.getByRole('tab', { name: /PC Setup/ })).toHaveAttribute('aria-selected', 'true'))
  })

  test('nobody else hears of it', async () => {
    for (const state of ['on', 'old-windows', 'unknown', null] as const) {
      const view = await start(state)
      await new Promise((resolve) => setTimeout(resolve, 30))
      expect(notice(NEVER) ?? notice(OFF)).toBeNull()
      view.unmount()
    }
  })
})
