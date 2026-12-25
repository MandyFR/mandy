import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test } from 'vitest'
import type { Config } from '../lib/backend/types'
import { i18n, t } from '../lib/i18n/index.svelte'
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

async function start(config: Partial<Config> = {}, liveCount = true) {
  const handle = testBackend({
    bootstrap: (boot) => ({
      ...boot,
      liveCount,
      config: { ...boot.config, shortcutsAsked: true, ...config },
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

  test('what a no sends is said before it is given: that it is counted once, then nothing', async () => {
    await start()
    await waitFor(() => expect(notice()).toBeInTheDocument())
    expect(notice()).toHaveTextContent('counted once, anonymously, then nothing more is sent')
  })

  // The switch in SETTINGS sends the same (live_count.rs), so its hint says the same.
  test.each([
    ['en', 'counted once, anonymously, then nothing more is sent'],
    ['fr', 'compté une seule fois, anonymement, puis plus rien n’est envoyé'],
    ['de', 'ein einziges Mal anonym gezählt, danach wird nichts mehr gesendet'],
    ['es', 'se cuenta una sola vez, de forma anónima, y después no se envía nada más'],
    ['pt', 'contado uma única vez, de forma anônima, e depois nada mais é enviado'],
    ['ru', 'учтётся один раз, анонимно, и больше ничего не отправится'],
  ] as const)('said in %s, by the notice and by the switch', (lang, words) => {
    i18n.setLang(lang)
    for (const text of [t('count.said.body'), t('settings.launcher.countPlays.hint')]) {
      expect(text.endsWith(words), text).toBe(true)
      expect(text).not.toMatch(/[–—]/)
    }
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
