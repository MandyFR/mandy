import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type { Bootstrap, Config, TeamMessage } from '../lib/backend/types'
import { i18n } from '../lib/i18n/index.svelte'
import { ALL_NEWS } from '../lib/news'
import { processStatus, testBackend, type TestBackendOptions } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

// What the launcher says by itself: the team's message (MessagePrompt), then once after an update the version's news
// (NewsDialog), one at a time.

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

const DISCORD = ['https:', '', 'discord.gg', 'sample'].join('/')
const message: TeamMessage = {
  id: 'sample-1',
  title: { en: 'Sample title', fr: 'Titre d’exemple' },
  text: { en: 'First <b>line</b>.\nSecond line.', fr: 'Première ligne.' },
  button: { label: { en: 'Join', fr: 'Rejoindre' }, url: DISCORD },
  date: Date.UTC(2026, 11, 22) / 1000,
}

let stores: Stores
let handle: ReturnType<typeof testBackend>

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

interface Options extends TestBackendOptions {
  message?: TeamMessage | null
  config?: Partial<Config>
  version?: string
}

/** The app of version 2.2.0 whose news were seen, unless `config` says otherwise. */
async function start({ message: said = null, config, version = '2.2.0', ...options }: Options = {}) {
  handle = testBackend({
    ...options,
    commands: { teamMessage: () => Promise.resolve(said), ...options.commands },
    bootstrap: (boot: Bootstrap) => ({
      ...boot,
      appVersion: version,
      config: { ...boot.config, newsSeen: '2.2.0', ...config },
    }),
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return handle
}

const prompt = () => screen.queryByTestId('team-message')
const news = () => screen.queryByTestId('news')
const saved = () => handle.calls.saveConfig?.at(-1)?.[0] as Config | undefined

describe('the team’s message', () => {
  test('shows its title, its text as text, its day and where its button goes', async () => {
    await start({ message })
    const dialog = await screen.findByRole('dialog', { name: 'Sample title' })
    expect(dialog).toHaveTextContent('Message from the Mandy team · December 22')
    expect([...dialog.querySelectorAll('p')].map((p) => p.textContent)).toEqual(['First <b>line</b>.', 'Second line.'])
    expect(dialog).toHaveTextContent('discord.gg/sample')
    expect(within(dialog).getByRole('button', { name: 'Join' })).toHaveFocus()
  })

  test('its button opens the page and leaves the window; "Got it" closes it for good', async () => {
    await start({ message })
    const dialog = await screen.findByRole('dialog', { name: 'Sample title' })
    const user = userEvent.setup()
    await user.click(within(dialog).getByRole('button', { name: 'Join' }))
    expect(handle.calls.openMessageLink).toEqual([[DISCORD]])
    expect(prompt()).toBeInTheDocument()
    await user.click(within(dialog).getByRole('button', { name: 'Got it' }))
    expect(prompt()).not.toBeInTheDocument()
    await waitFor(() => expect(saved()?.messagesSeen).toEqual(['sample-1']))
    // The same file read again says nothing more; another id does.
    await stores.message.check()
    flushSync()
    expect(prompt()).not.toBeInTheDocument()
  })

  test('Escape closes it too, and the focus goes back where it was', async () => {
    let say: (value: TeamMessage | null) => void = () => {}
    await start({ commands: { teamMessage: () => new Promise((resolve) => (say = resolve)) } })
    const play = document.querySelector<HTMLButtonElement>('button.play')!
    play.focus()
    say(message)
    await screen.findByRole('dialog', { name: 'Sample title' })
    expect(play).not.toHaveFocus()
    await userEvent.setup().keyboard('{Escape}')
    expect(prompt()).not.toBeInTheDocument()
    expect(play).toHaveFocus()
    expect(stores.settings.config.messagesSeen).toEqual(['sample-1'])
  })

  test('Tab stays inside', async () => {
    await start({ message })
    const dialog = await screen.findByRole('dialog', { name: 'Sample title' })
    const user = userEvent.setup()
    const [gotIt, join] = within(dialog).getAllByRole('button')
    await user.tab()
    expect(gotIt).toHaveFocus()
    await user.tab({ shift: true })
    expect(join).toHaveFocus()
  })

  test('is in the launcher’s language, else in English', async () => {
    i18n.setLang('fr')
    await start({ message, config: { language: 'fr' } })
    expect(await screen.findByRole('dialog', { name: 'Titre d’exemple' })).toHaveTextContent('22 décembre')
    stores.settings.setLanguage('de')
    expect(await screen.findByRole('dialog', { name: 'Sample title' })).toBeInTheDocument()
  })

  test('is not shown again to a player who closed it', async () => {
    await start({ message, config: { messagesSeen: ['older', 'sample-1'] } })
    await waitFor(() => expect(stores.message.settled).toBe(true))
    expect(prompt()).not.toBeInTheDocument()
  })

  test('nothing to say, or no answer: no window, no notice, and PLAY is there', async () => {
    await start({ commands: { teamMessage: () => Promise.reject(new Error('offline')) } })
    await waitFor(() => expect(stores.message.settled).toBe(true))
    expect(prompt()).not.toBeInTheDocument()
    expect(stores.notices.items).toEqual([])
    expect(document.querySelector('button.play')).toBeEnabled()
  })

  test('PLAY never waits for it, and it never covers a start or a game', async () => {
    let say: (value: TeamMessage | null) => void = () => {}
    await start({ commands: { teamMessage: () => new Promise((resolve) => (say = resolve)) } })
    await userEvent.setup().click(document.querySelector('button.play')!)
    await waitFor(() => expect(handle.calls.startProcess).toHaveLength(1))
    handle.emit.status(processStatus({ message: 'Starting Play' }))
    say(message)
    await waitFor(() => expect(stores.message.current).not.toBeNull())
    flushSync()
    expect(prompt()).not.toBeInTheDocument()
    handle.emit.status(processStatus({ active: false, message: 'Exited', playedSecs: 60 }))
    expect(await screen.findByTestId('team-message')).toBeInTheDocument()
  })

  test('a message without a button has only its way out', async () => {
    await start({ message: { ...message, button: null, date: null } })
    const dialog = await screen.findByRole('dialog', { name: 'Sample title' })
    expect(
      within(dialog)
        .getAllByRole('button')
        .map((b) => b.textContent),
    ).toEqual(['Got it'])
    expect(within(dialog).getByRole('button')).toHaveFocus()
    expect(dialog).toHaveTextContent('Message from the Mandy team')
    expect(dialog).not.toHaveTextContent('·')
  })
})

describe('the news of a version', () => {
  const texts = ALL_NEWS.find((n) => n.version === '2.2.0')!.texts

  test('show once after an update, then never by themselves', async () => {
    await start({ config: { newsSeen: '2.1.4' } })
    const dialog = await screen.findByRole('dialog', { name: texts.en.title })
    expect(dialog).toHaveTextContent('You are now on 2.2.0')
    await userEvent.setup().click(within(dialog).getByRole('button', { name: 'Got it' }))
    expect(news()).not.toBeInTheDocument()
    await waitFor(() => expect(saved()?.newsSeen).toBe('2.2.0'))
  })

  test('show to a player whose launcher had no news before', async () => {
    await start({ config: { newsSeen: '' } })
    expect(await screen.findByTestId('news')).toBeInTheDocument()
  })

  test('not after a first install, whose version is seen from the start', async () => {
    await start()
    await waitFor(() => expect(stores.message.settled).toBe(true))
    expect(news()).not.toBeInTheDocument()
  })

  test('not for a version without a file of its own', async () => {
    await start({ version: '2.2.1', config: { newsSeen: '2.2.0' } })
    await waitFor(() => expect(stores.message.settled).toBe(true))
    expect(news()).not.toBeInTheDocument()
  })

  test('"What’s new" opens them again, and all the changes open in the browser', async () => {
    await start({ version: '2.2.1' })
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'What’s new' }))
    const dialog = screen.getByRole('dialog', { name: texts.en.title })
    expect(dialog).toHaveTextContent('Version 2.2.0')
    await user.click(within(dialog).getByRole('button', { name: 'See all changes' }))
    expect(handle.calls.openLink).toEqual([['release-notes']])
    await user.keyboard('{Escape}')
    expect(news()).not.toBeInTheDocument()
  })

  test('no button without news to show', async () => {
    await start({ version: '1.0.0' })
    expect(screen.queryByRole('button', { name: 'What’s new' })).not.toBeInTheDocument()
  })

  test('the line on the count of players is there only when the launcher counts', async () => {
    const line = texts.en.items.find((item) => item.needs === 'liveCount')!.name
    await start({ config: { newsSeen: '2.1.4' } })
    await screen.findByTestId('news')
    expect(screen.queryByText(line)).not.toBeInTheDocument()
  })

  test('come after the team’s message', async () => {
    await start({ message, config: { newsSeen: '2.1.4' } })
    await screen.findByTestId('team-message')
    expect(news()).not.toBeInTheDocument()
    await userEvent.setup().keyboard('{Escape}')
    expect(await screen.findByTestId('news')).toBeInTheDocument()
    expect(prompt()).not.toBeInTheDocument()
  })

  test('wait for the message three seconds at most', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    handle = testBackend({
      commands: { teamMessage: () => new Promise(() => {}) },
      bootstrap: (boot) => ({ ...boot, appVersion: '2.2.0', config: { ...boot.config, newsSeen: '2.1.4' } }),
    })
    render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
    await vi.advanceTimersByTimeAsync(500)
    flushSync()
    expect(screen.getByRole('tablist')).toBeInTheDocument()
    expect(news()).not.toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(3000)
    flushSync()
    expect(news()).toBeInTheDocument()
  })
})

describe('PLAY on the other pages', () => {
  const bar = () => screen.queryByTestId('play-bar')
  const go = (name: RegExp) => fireEvent.click(screen.getByRole('tab', { name }))

  test('is at the foot of every page but PLAY, with the state and what it starts with', async () => {
    await start()
    expect(bar()).not.toBeInTheDocument()
    for (const name of [/^Benchmark/, /^PC Setup/, /^Settings/, /^Mods/, /^Console/]) {
      await go(name)
      expect(within(bar()!).getByTestId('chip-text')).toHaveTextContent('Ready')
      expect(within(bar()!).getByTestId('play-bar-summary')).toHaveTextContent('Series X · 1920 × 1080 · v2.2.0')
      expect(document.querySelectorAll('button.play')).toHaveLength(1)
      // One status at a time: the top bar leaves it to this one.
      expect(screen.getAllByTestId('status-chip')).toHaveLength(1)
    }
    await go(/^Play/)
    expect(bar()).not.toBeInTheDocument()
    expect(screen.getAllByTestId('status-chip')).toHaveLength(1)
  })

  test('starts and stops the game as the button of PLAY does', async () => {
    await start()
    await go(/^Settings/)
    const user = userEvent.setup()
    const button = () => bar()!.querySelector<HTMLButtonElement>('button.play')!
    await user.click(button())
    await waitFor(() => expect(handle.calls.startProcess?.map((args) => args[1])).toEqual(['play']))
    handle.emit.status(processStatus({ message: 'Starting Play' }))
    flushSync()
    expect(within(bar()!).getByTestId('chip-text')).toHaveTextContent('Launching')
    expect(button()).toHaveAttribute('data-screen', 'starting')
    // Past the time of a double click, a press stops it.
    await new Promise((resolve) => setTimeout(resolve, 520))
    await user.click(button())
    await waitFor(() => expect(handle.calls.stopProcess).toHaveLength(1))
  })

  test('says the profile the settings are, and follows a change', async () => {
    await start()
    await go(/^Settings/)
    expect(screen.getByTestId('play-bar-summary')).toHaveTextContent(/^Custom · Series X/)
    await waitFor(() => expect(stores.hardware.current).not.toBeNull())
    stores.settings.applyProfile('ultra', stores.hardware.current)
    flushSync()
    expect(screen.getByTestId('play-bar-summary')).toHaveTextContent(/^Ultra · PS5 Pro/)
  })

  test('a run that fails there says why there; an older failure does not follow the player', async () => {
    await start()
    await go(/^Settings/)
    handle.emit.status(processStatus({ message: 'Starting Play' }))
    handle.emit.status(processStatus({ active: false, failed: true, message: 'It failed', reason: 'other' }))
    const alert = await screen.findByRole('alert')
    expect(alert.closest('[data-notice-slot]')).not.toBeNull()
    await go(/^Play/)
    expect(screen.getByRole('alert')).toBeInTheDocument()
    await go(/^Console/)
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})
