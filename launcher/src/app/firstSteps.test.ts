import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type { Config, CurrentSave, SaveSource, TeamMessage } from '../lib/backend/types'
import { i18n } from '../lib/i18n/index.svelte'
import { testBackend, type TestBackendOptions } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

// The very first opening, and the way to the saves that PLAY keeps after it.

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
let handle: ReturnType<typeof testBackend>

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})
afterEach(() => vi.restoreAllMocks())

const NONE: CurrentSave = { slots: 0, newest: 0, title: null, auto: false }
const OWN: CurrentSave = { slots: 2, newest: 1_765_000_000, title: 'Own chapter', auto: false }
const found = (over: Partial<SaveSource>): SaveSource => ({
  savesDir: 'C:\\Users\\Sample\\AppData\\Roaming\\app.sample.game\\data\\7952987A\\saves',
  kind: 'folder',
  label: 'app.sample.game',
  slots: 6,
  newest: 1_766_600_000,
  copied: 0,
  bytes: 0,
  title: 'Newest chapter',
  auto: false,
  current: false,
  dataDir: null,
  ...over,
})
const NEWEST = found({})
const OLDER = found({
  savesDir: 'D:\\Games\\Other\\data\\7952987A\\saves',
  label: 'Other',
  slots: 1,
  newest: 1_764_000_000,
  title: null,
})

interface Start extends TestBackendOptions {
  config?: Partial<Config>
  own?: CurrentSave
  saves?: SaveSource[]
}

/** The app at its first opening with the game found, unless `config` says otherwise. */
async function start({ config, own = NONE, saves = [NEWEST, OLDER], ...options }: Start = {}) {
  handle = testBackend({
    ...options,
    commands: {
      currentSave: () => Promise.resolve(own),
      findSaves: () => Promise.resolve(saves),
      teamMessage: () => Promise.resolve(null),
      ...options.commands,
    },
    bootstrap: (boot) => {
      const seen = { ...boot, config: { ...boot.config, shortcutsAsked: false, firstSteps: true, ...config } }
      return options.bootstrap?.(seen) ?? seen
    },
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  return userEvent.setup()
}

const steps = () => screen.queryByTestId('first-run')
const inSteps = () => within(steps()!)
const go = (name: string) => inSteps().getByRole('button', { name })
const saved = () => handle.calls.saveConfig?.at(-1)?.[0] as Config | undefined
const frame = () => screen.getByTestId('app-frame')
const line = () => screen.getByTestId('saves-line')

describe('the first opening', () => {
  test('is shown with everything found: the steps done are ticked, and Continue leads to PLAY and nowhere else', async () => {
    const user = await start({ saves: [] })
    const marks = [...steps()!.querySelectorAll('.num')].map((mark) => mark.textContent)
    expect(marks).toEqual(['✓', '✓', '3'])
    expect(steps()).toHaveTextContent('C:\\Example\\Game')
    // One thing at a time: no box over the steps.
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).not.toBeInTheDocument()
    await user.click(go('Continue'))
    expect(steps()).not.toBeInTheDocument()
    expect(frame()).toHaveAttribute('data-page', 'play')
    expect(screen.queryByRole('dialog', { name: 'Shortcuts' })).not.toBeInTheDocument()
    await waitFor(() => expect(saved()).toMatchObject({ shortcutsAsked: true }))
    expect(saved()).not.toHaveProperty('firstSteps')
    expect(screen.getByRole('button', { name: 'PLAY' })).toBeEnabled()
  })

  test('the saves found are listed with their date, how many and their folder, the newest chosen; the button imports it', async () => {
    let here = NONE
    const user = await start({
      commands: {
        currentSave: () => Promise.resolve(here),
        importSaves: () => {
          here = { slots: 6, newest: NEWEST.newest, title: NEWEST.title, auto: false }
          return Promise.resolve({ code: 'imported', folder: null, listed: false, detail: null })
        },
      },
    })
    const newest = await waitFor(() => inSteps().getByRole('radio', { name: /^Newest chapter/ }))
    expect(newest).toBeChecked()
    const row = newest.closest('label') as HTMLElement
    expect(row).toHaveTextContent('12/24/25')
    expect(row).toHaveTextContent('6 saves')
    // The end of the folder is a part of its own, which is not cut; the whole of it is in the tooltip.
    expect(row.querySelector('.path .end')).toHaveTextContent(/^app\.sample\.game\\data$/)
    expect(row.title).toContain('C:\\Users\\Sample\\AppData\\Roaming\\app.sample.game\\data')
    expect(row.title).not.toContain('7952987A')
    expect(inSteps().getByRole('radio', { name: /^Other/ })).not.toBeChecked()

    await user.click(go('Import and continue'))
    await waitFor(() => expect(steps()).not.toBeInTheDocument())
    expect(handle.calls.importSaves).toEqual([[NEWEST.savesDir, 'C:\\Example\\Data']])
    expect(frame()).toHaveAttribute('data-page', 'play')
    await waitFor(() => expect(line()).toHaveTextContent('Save: Newest chapter · 12/24/25'))
  })

  test('"Start a new game" imports nothing', async () => {
    const user = await start()
    await user.click(await waitFor(() => inSteps().getByRole('radio', { name: 'Start a new game' })))
    await user.click(go('Continue'))
    expect(steps()).not.toBeInTheDocument()
    expect(handle.calls.importSaves).toBeUndefined()
    // They are still a press away.
    expect(line()).toHaveTextContent('Saves found on this PC')
  })

  test('nothing found: a sentence and a folder to pick, whose saves are then chosen', async () => {
    const picked = found({ savesDir: 'E:\\USB\\data\\7952987A\\saves', kind: 'chosen', label: 'USB' })
    let asked = false
    const user = await start({
      commands: { findSaves: (_dir, _game, extra) => Promise.resolve(((asked ||= !!extra), extra ? [picked] : [])) },
    })
    await waitFor(() => expect(steps()).toHaveTextContent('None found on this PC. If you have some elsewhere'))
    expect(go('Continue')).toBeEnabled()
    stores.dialogs.pickFolder = () => Promise.resolve('E:\\USB')
    await user.click(inSteps().getByRole('button', { name: 'Pick a folder…' }))
    expect(await waitFor(() => inSteps().getByRole('radio', { name: /^Newest chapter/ }))).toBeChecked()
    expect(asked).toBe(true)
    expect(go('Import and continue')).toBeEnabled()
  })

  test('a picked folder without saves says so, and Continue still goes on', async () => {
    const user = await start({ saves: [] })
    stores.dialogs.pickFolder = () => Promise.resolve('E:\\Empty')
    await user.click(inSteps().getByRole('button', { name: 'Pick a folder…' }))
    await waitFor(() => expect(steps()).toHaveTextContent('E:\\Empty'))
    expect(go('Continue')).toBeEnabled()
  })

  test('a search that does not end holds nothing back', async () => {
    const user = await start({ commands: { findSaves: () => new Promise(() => {}) } })
    await waitFor(() => expect(steps()).toHaveTextContent('Looking for saves on this PC…'))
    await user.click(go('Continue'))
    expect(steps()).not.toBeInTheDocument()
  })

  test('saves found after the player chose none do not choose for them', async () => {
    let answer: (sources: SaveSource[]) => void = () => {}
    const user = await start({
      commands: { findSaves: () => new Promise<SaveSource[]>((resolve) => (answer = resolve)) },
    })
    await waitFor(() => expect(handle.calls.findSaves).toHaveLength(1))
    answer([NEWEST])
    await user.click(await waitFor(() => inSteps().getByRole('radio', { name: 'Start a new game' })))
    await stores.settings.setPath('gameDir', 'D:\\Another')
    await waitFor(() => expect(handle.calls.findSaves).toHaveLength(2))
    answer([NEWEST, OLDER])
    await waitFor(() => expect(inSteps().getAllByRole('radio')).toHaveLength(3))
    expect(inSteps().getByRole('radio', { name: 'Start a new game' })).toBeChecked()
  })

  test('an import refused is said in the step and nothing else is done; the player can go on without it', async () => {
    const user = await start({
      commands: {
        importSaves: () => Promise.resolve({ code: 'held', folder: null, listed: false, detail: null }),
      },
    })
    await waitFor(() => expect(go('Import and continue')).toBeEnabled())
    await user.click(go('Import and continue'))
    await waitFor(() => expect(steps()).toHaveTextContent('Another program is using the saves'))
    expect(handle.calls.createShortcuts).toBeUndefined()
    expect(stores.settings.config).toMatchObject({ firstSteps: true, shortcutsAsked: false })
    await user.click(inSteps().getByRole('radio', { name: 'Start a new game' }))
    expect(steps()).not.toHaveTextContent('Another program is using the saves')
    await user.click(go('Continue'))
    expect(steps()).not.toBeInTheDocument()
  })

  test('saves already in Mandy tick the step without a search; the others are shown on request, and none is chosen', async () => {
    const user = await start({ own: OWN })
    await waitFor(() => expect(screen.getByTestId('first-run-saves')).toHaveTextContent('Current: Own chapter'))
    expect(screen.getByTestId('first-run-saves')).toHaveTextContent('✓')
    expect(handle.calls.findSaves).toBeUndefined()
    await user.click(within(screen.getByTestId('first-run-saves')).getByRole('button', { name: 'Switch' }))
    expect(await waitFor(() => inSteps().getByRole('radio', { name: 'Keep the one in Mandy' }))).toBeChecked()
    expect(go('Continue')).toBeEnabled()
  })
})

describe('the shortcuts, asked in the steps', () => {
  const box = () => inSteps().queryByRole('checkbox')

  test('are ticked, and made by the last button alone', async () => {
    const user = await start({ saves: [] })
    expect(box()).toBeChecked()
    expect(handle.calls.createShortcuts).toBeUndefined()
    await user.click(go('Continue'))
    await waitFor(() => expect(handle.calls.createShortcuts).toHaveLength(1))
  })

  test('unticked, none is made and the question is answered', async () => {
    const user = await start({ saves: [] })
    await user.click(box()!)
    await user.click(go('Continue'))
    await waitFor(() => expect(saved()).toMatchObject({ shortcutsAsked: true }))
    expect(handle.calls.createShortcuts).toBeUndefined()
  })

  test('a player who answered already is not asked again', async () => {
    const user = await start({ saves: [], config: { shortcutsAsked: true } })
    expect(box()).not.toBeInTheDocument()
    await user.click(go('Continue'))
    expect(handle.calls.createShortcuts).toBeUndefined()
  })
})

describe('one thing at a time', () => {
  const message: TeamMessage = {
    id: 'sample-1',
    title: { en: 'Sample title' },
    text: { en: 'Sample.' },
    button: null,
    date: 1,
  }

  test('the team’s message waits for the steps', async () => {
    const user = await start({ saves: [], commands: { teamMessage: () => Promise.resolve(message) } })
    await waitFor(() => expect(handle.calls.teamMessage).toHaveLength(1))
    expect(screen.queryByTestId('team-message')).not.toBeInTheDocument()
    await user.click(go('Continue'))
    expect(await screen.findByTestId('team-message')).toBeInTheDocument()
  })

  test('the install box comes before the steps, not over them', async () => {
    await start({
      bootstrap: (boot) => ({
        ...boot,
        selfInstall: {
          state: 'offer',
          mode: 'copy',
          defaultDir: 'C:\\Mandy',
          currentDir: 'C:\\Users\\Sample\\Downloads\\mandy',
          drives: [{ root: 'C:\\', freeBytes: 40 * 2 ** 30, totalBytes: 500 * 2 ** 30 }],
          lowSpaceBytes: 1e9,
        },
      }),
    })
    expect(stores.selfInstall.shown).toBe(true)
    expect(steps()).not.toBeInTheDocument()
    expect(handle.calls.findSaves).toBeUndefined()
  })
})

describe('a player who updates', () => {
  const HERE: Partial<Config> = { shortcutsAsked: true, firstSteps: undefined }

  test('with saves sees no steps and no box, and PLAY says which save it is', async () => {
    const user = await start({ own: OWN, config: HERE })
    expect(steps()).not.toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(frame()).toHaveAttribute('data-page', 'play')
    await waitFor(() => expect(line()).toHaveTextContent('Save: Own chapter · 12/06/25'))
    expect(handle.calls.findSaves).toBeUndefined()
    // The others are a press away, without PC SETUP.
    await user.click(within(line()).getByRole('button', { name: 'Switch' }))
    const drawer = await screen.findByRole('dialog', { name: 'Your saves' })
    await waitFor(() => expect(within(drawer).getByRole('radio', { name: /^Newest chapter/ })).toBeInTheDocument())
    const row = within(drawer)
      .getByRole('radio', { name: /^Newest chapter/ })
      .closest('label') as HTMLElement
    expect(row.querySelector('.path .end')).toHaveTextContent('app.sample.game\\data')
    expect(frame()).toHaveAttribute('data-page', 'play')
    await user.click(within(row).getByRole('radio'))
    await user.click(within(drawer).getByRole('button', { name: 'Import' }))
    await waitFor(() => expect(handle.calls.importSaves).toEqual([[NEWEST.savesDir, 'C:\\Example\\Data']]))
  })

  test('without saves is told on PLAY that there are some, for as long as it is so', async () => {
    await start({ config: HERE })
    await waitFor(() => expect(line()).toHaveTextContent('Saves found on this PC'))
    expect(within(line()).getByRole('button', { name: 'Import' })).toBeInTheDocument()
    expect(steps()).not.toBeInTheDocument()
    expect(document.querySelector('[data-notice]')).toBeNull()
  })

  test('without any anywhere still has the way to pick a folder', async () => {
    await start({ config: HERE, saves: [] })
    await waitFor(() => expect(line()).toHaveTextContent('No save yet'))
    expect(within(line()).getByRole('button', { name: 'Import' })).toBeInTheDocument()
  })

  test('from a launcher that had not asked about the shortcuts is asked in a box, as before', async () => {
    await start({ own: OWN, config: { shortcutsAsked: false, firstSteps: undefined } })
    expect(steps()).not.toBeInTheDocument()
    expect(screen.getByRole('dialog', { name: 'Shortcuts' })).toBeInTheDocument()
  })
})
