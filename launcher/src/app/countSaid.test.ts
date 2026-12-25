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

async function start(config: Partial<Config> = {}, liveCount = true) {
  const handle = testBackend({
    bootstrap: (boot) => ({
      ...boot,
      liveCount,
      config: { ...boot.config, shortcutsAsked: true, savesOffered: true, ...config },
    }),
  })
  render(App, { backend: handle.backend, motionEnv: env })
  await screen.findByRole('tablist')
  return handle
}

const TITLE = 'How many people are playing?'
const notice = () => (screen.queryByText(TITLE)?.closest('[data-notice]') ?? null) as HTMLElement | null
const saved = (handle: Awaited<ReturnType<typeof start>>) => handle.calls.saveConfig?.at(-1)?.[0] as Config | undefined

describe('that the player is counted is said once', () => {
  test('OK: they stay counted, and it is not said again', async () => {
    const handle = await start()
    await waitFor(() => expect(notice()).toBeInTheDocument())
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'OK' }))
    expect(notice()).not.toBeInTheDocument()
    await waitFor(() => expect(saved(handle)).toMatchObject({ countSaid: true }))
    expect(saved(handle)!.countPlays).not.toBe(false)
  })

  test('"Don’t count me": the count is off, as from the settings', async () => {
    const handle = await start()
    await waitFor(() => expect(notice()).toBeInTheDocument())
    await userEvent.setup().click(within(notice()!).getByRole('button', { name: 'Don’t count me' }))
    expect(notice()).not.toBeInTheDocument()
    await waitFor(() => expect(saved(handle)).toMatchObject({ countSaid: true, countPlays: false }))
  })

  test.each([
    ['said already', { countSaid: true }, true],
    ['the player had said no', { countPlays: false }, true],
    ['the shortcuts question is still up', { shortcutsAsked: false }, true],
    ['a launcher that counts nothing', {}, false],
  ] as const)('not shown: %s', async (_, config, liveCount) => {
    await start(config, liveCount)
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(notice()).not.toBeInTheDocument()
  })
})
