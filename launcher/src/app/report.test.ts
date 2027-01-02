import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync } from 'svelte'
import { beforeEach, describe, expect, test } from 'vitest'
import type { Commands } from '../lib/backend'
import type { BugReport, MyReport, SentReport } from '../lib/backend/types'
import { i18n } from '../lib/i18n/index.svelte'
import { processStatus, testBackend } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import { canWriteBack, pieces, reportText, toGoOnWith, written } from '../lib/state/report'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

// The bug report the player sends to the team (ReportDialog, report.svelte.ts): offered after a crash and on PC SETUP.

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

const made: BugReport = {
  v: '2.2.0',
  bug: 'crash:game+23cf683',
  title: 'Crash 0xc0000005 in game+0x23cf683',
  pc: 'GPU: Sample card\nRAM: 32 GB',
  log: 'line one\n<b>line two</b>',
}

let stores: Stores
let handle: ReturnType<typeof testBackend>
const user = userEvent.setup()

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
})

async function start(sent: SentReport | Error = { kind: 'sent', number: 3 }, commands: Partial<Commands> = {}) {
  handle = testBackend({
    commands: {
      prepareReport: () => Promise.resolve(made),
      sendReport: () => (sent instanceof Error ? Promise.reject(sent) : Promise.resolve(sent)),
      ...commands,
    },
  })
  render(App, { backend: handle.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
}

function crash(reportable = true): void {
  handle.emit.status(processStatus({ kind: 'play', active: true, message: 'Game running' }))
  handle.emit.status(
    processStatus({
      kind: 'play',
      active: false,
      failed: true,
      message: 'Crash',
      reason: 'access_violation',
      reportable,
    }),
  )
  flushSync()
}

const offer = () => screen.queryByRole('button', { name: 'Send the report' })
const dialog = () => screen.queryByTestId('report')
const button = (name: string) => within(dialog()!).getByRole('button', { name })
const status = () => within(dialog()!).getByRole('status')
const calls = (name: string) => handle.calls[name] ?? []

async function openAfterCrash(): Promise<void> {
  crash()
  await user.click(offer()!)
  await waitFor(() => expect(button('Send')).toBeEnabled())
}

describe('a report on a crash', () => {
  test('is offered beside the logs, and nothing leaves before the press of Send', async () => {
    await start()
    expect(offer()).not.toBeInTheDocument()
    crash()
    expect(screen.getByRole('button', { name: 'Export logs' })).toBeInTheDocument()
    expect(calls('prepareReport')).toEqual([])
    await user.click(offer()!)
    expect(screen.getByRole('dialog', { name: 'Send the crash report' })).toBeInTheDocument()
    await waitFor(() => expect(button('Send')).toBeEnabled())
    expect(calls('prepareReport').map((args) => args.slice(1))).toEqual([[false, true]])

    const said = screen.getByRole('textbox', { name: /What were you doing\?/ })
    expect(said).toHaveFocus()
    await user.type(said, 'Driving{Enter}at night')
    await user.click(screen.getByText('See what will be sent'))
    expect(calls('sendReport')).toEqual([])

    await user.click(button('Send'))
    expect(calls('sendReport')).toEqual([['Driving\nat night']])
    await waitFor(() => expect(status()).toHaveTextContent('Thank you, report no. 3'))
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
    expect(button('Close')).toHaveFocus()
    await user.click(button('Close'))
    expect(dialog()).not.toBeInTheDocument()
    // It arrived: not offered again for this crash, but for the next one.
    expect(offer()).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Export logs' })).toBeInTheDocument()
    stores.run.dismiss()
    crash()
    expect(offer()).toBeInTheDocument()
    expect(calls('sendReport')).toHaveLength(1)
  })

  test('is not offered for an end that is no bug', async () => {
    await start()
    crash(false)
    expect(screen.getByRole('button', { name: 'Export logs' })).toBeInTheDocument()
    expect(offer()).not.toBeInTheDocument()
  })

  test('shows the very text that leaves, as text', async () => {
    await start()
    await openAfterCrash()
    await user.type(screen.getByRole('textbox', { name: /What were you doing\?/ }), ' in a `car` ')
    await user.click(screen.getByText('See what will be sent'))
    expect(screen.getByRole('region', { name: 'See what will be sent' }).textContent).toBe(
      [
        'v: 2.2.0',
        'bug: crash:game+23cf683',
        'title: Crash 0xc0000005 in game+0x23cf683',
        "said: in a 'car'",
        'pc:',
        'GPU: Sample card',
        'RAM: 32 GB',
        'log:',
        'line one',
        '<b>line two</b>',
        '',
      ].join('\n'),
    )
  })

  test('Cancel and Escape send nothing and keep what was written', async () => {
    await start()
    await openAfterCrash()
    await user.keyboard('half a sentence')
    await user.click(button('Cancel'))
    expect(dialog()).not.toBeInTheDocument()
    await user.click(offer()!)
    expect(screen.getByRole('textbox', { name: /What were you doing\?/ })).toHaveValue('half a sentence')
    await user.keyboard('{Escape}')
    expect(dialog()).not.toBeInTheDocument()
    expect(offer()).toHaveFocus()
    expect(calls('sendReport')).toEqual([])
  })

  test('several sent already, no network, a development version: said so, and it can be kept as a file', async () => {
    for (const [sent, text] of [
      [{ kind: 'many' }, 'You already sent several, try again later'],
      [{ kind: 'failed' }, 'Not sent. Nothing is lost: you can try again or save the report'],
      [new Error('gone'), 'Not sent. Nothing is lost: you can try again or save the report'],
      [{ kind: 'development' }, 'Development version: nothing is sent'],
    ] as [SentReport | Error, string][]) {
      cleanup()
      await start(sent, { saveReport: () => Promise.resolve('C:\\Example\\logs\\mandy-report-5.txt') })
      await openAfterCrash()
      expect(within(dialog()!).queryByRole('button', { name: 'Save the report' })).not.toBeInTheDocument()
      await user.keyboard('driving')
      await user.click(button('Send'))
      await waitFor(() => expect(status()).toHaveTextContent(text))
      expect(button('Try again')).toHaveFocus()
      await user.click(button('Save the report'))
      expect(calls('saveReport')).toEqual([['driving']])
      await waitFor(() => expect(status()).toHaveTextContent('Saved: mandy-report-5.txt'))
      expect(screen.getByRole('textbox', { name: /What were you doing\?/ })).toHaveValue('driving')
      await user.click(button('Try again'))
      expect(calls('sendReport')).toHaveLength(2)
      stores.dispose()
    }
  })

  test('a launcher built without the relay offers to save the report, never to send it', async () => {
    const boot = await testBackend().backend.commands.bootstrap()
    await start(undefined, {
      bootstrap: () => Promise.resolve({ ...boot, sendsReports: false }),
      saveReport: () => Promise.resolve('C:\\Example\\logs\\mandy-report-5.txt'),
    })
    crash()
    await user.click(screen.getByRole('button', { name: 'Save the report' }))
    await waitFor(() => expect(within(dialog()!).getByRole('button', { name: 'Save the report' })).toBeEnabled())
    expect(dialog()).toHaveTextContent('This Mandy has nowhere to send it: save it')
    expect(within(dialog()!).queryByRole('button', { name: 'Send' })).not.toBeInTheDocument()
    await user.type(screen.getByRole('textbox', { name: /What were you doing\?/ }), 'driving')
    await user.click(within(dialog()!).getByRole('button', { name: 'Save the report' }))
    await waitFor(() => expect(status()).toHaveTextContent('Saved: mandy-report-5.txt'))
    expect(calls('saveReport')).toEqual([['driving']])
    expect(calls('sendReport')).toEqual([])
    await user.click(button('Close'))
    expect(dialog()).not.toBeInTheDocument()
  })

  test('one press sends one report, and the window stays until it is known how it went', async () => {
    let answer: (sent: SentReport) => void = () => {}
    await start(undefined, { sendReport: () => new Promise((resolve) => (answer = resolve)) })
    await openAfterCrash()
    await user.dblClick(button('Send'))
    expect(calls('sendReport')).toHaveLength(1)
    expect(status()).toHaveTextContent('Sending…')
    await user.keyboard('{Escape}')
    expect(dialog()).toBeInTheDocument()
    answer({ kind: 'sent', number: 1 })
    await waitFor(() => expect(status()).toHaveTextContent('Thank you, report no. 1'))
  })

  test('a report that cannot be made or saved says why', async () => {
    await start({ kind: 'failed' }, { prepareReport: () => Promise.reject('no log') })
    crash()
    await user.click(offer()!)
    await waitFor(() => expect(status()).toHaveTextContent('The report could not be made: no log'))
    expect(button('Send')).toBeDisabled()
    stores.dispose()
    cleanup()
    await start({ kind: 'failed' }, { saveReport: () => Promise.reject('disk full') })
    await openAfterCrash()
    await user.click(button('Send'))
    await waitFor(() => expect(button('Save the report')).toBeEnabled())
    await user.click(button('Save the report'))
    await waitFor(() => expect(status()).toHaveTextContent('The report could not be saved: disk full'))
  })

  test('Tab goes through the fields, the fold and the buttons, and stays inside', async () => {
    await start()
    await openAfterCrash()
    const reached = (): string => {
      const at = document.activeElement!
      return at.id || at.tagName + ':' + (at.textContent ?? '').trim().slice(0, 8)
    }
    const stops = [reached()]
    for (let i = 0; i < 3; i++) {
      await user.tab()
      stops.push(reached())
    }
    expect(stops).toEqual(['report-said', 'SUMMARY:See what', 'BUTTON:Cancel', 'BUTTON:Send'])
    await user.tab()
    expect(reached()).toBe('report-said')
    // Open, the fold's text is a stop too: it scrolls.
    await user.click(screen.getByText('See what will be sent'))
    await user.tab()
    expect(document.activeElement?.tagName).toBe('PRE')
  })
})

describe('a report made by hand', () => {
  const entry = () => within(screen.getByRole('banner')).getByRole('button', { name: 'Report a bug' })

  test('opens from the bar on every page, about no crash, and nothing leaves by itself', async () => {
    await start()
    expect(entry()).toHaveTextContent('Bug?')
    expect(entry()).toHaveAttribute('title', 'Report a bug')
    const pages = screen.getAllByRole('tab')
    expect(pages.length).toBeGreaterThan(4)
    for (const tab of pages) {
      await user.click(tab)
      await waitFor(() => expect(tab).toHaveAttribute('aria-selected', 'true'))
      await user.click(entry())
      expect(screen.getByRole('dialog', { name: 'Report a bug' })).toBeInTheDocument()
      await waitFor(() => expect(button('Send')).toBeInTheDocument())
      await user.click(button('Cancel'))
      await waitFor(() => expect(dialog()).not.toBeInTheDocument())
    }
    expect(calls('prepareReport').map((args) => args.slice(1))).toEqual(pages.map(() => [false, false]))
    expect(calls('sendReport')).toEqual([])
  })

  test('opens from the bar while the game runs, which goes on', async () => {
    await start()
    handle.emit.status(processStatus({ kind: 'play', active: true, message: 'Game running' }))
    flushSync()
    await user.click(entry())
    expect(screen.getByRole('dialog', { name: 'Report a bug' })).toBeInTheDocument()
    expect(calls('stopProcess')).toEqual([])
    expect(stores.run.active).toBe(true)
  })

  test('opens from PC SETUP’s help card, about no crash', async () => {
    await start()
    await user.click(screen.getByRole('tab', { name: 'PC Setup' }))
    const card = (await screen.findByRole('heading', { name: 'Something wrong?' })).closest('section') as HTMLElement
    await user.click(within(card).getByRole('button', { name: /Report a bug/ }))
    expect(screen.getByRole('dialog', { name: 'Report a bug' })).toBeInTheDocument()
    await waitFor(() => expect(calls('prepareReport').map((args) => args.slice(1))).toEqual([[false, false]]))
    // The logs' own button is still there.
    expect(screen.getByRole('button', { name: /Export logs/, hidden: true })).toBeInTheDocument()
  })
})

describe('the reports already sent', () => {
  const entry = (name = 'Report a bug') => within(screen.getByRole('banner')).getByRole('button', { name })
  const report = (number: number, more: Partial<MyReport> = {}): MyReport => ({
    number,
    sentAt: Math.floor(Date.now() / 1000) - 7200,
    about: 'driving at night',
    crash: false,
    state: 'looking',
    version: '',
    answer: '',
    news: false,
    key: 'k',
    back: '',
    bug: 'manual',
    ...more,
  })
  const items = () => within(screen.getByRole('list', { name: 'My reports' })).getAllByRole('listitem')

  test('a player who sent none sees nothing of it', async () => {
    await start()
    expect(calls('myReports')).toEqual([[true]])
    await user.click(entry())
    expect(within(dialog()!).queryByRole('radio')).not.toBeInTheDocument()
    expect(calls('myReports')).toHaveLength(1)
  })

  test('each has its number, its words, where the team is and the answer; what is new is told of until it was seen', async () => {
    const mine = [
      report(21, { about: '', crash: true }),
      report(16, { state: 'fixed', version: '2.2.2', news: true, answer: 'Found **it**.\nPut `A=1` there <b>now</b>' }),
    ]
    await start(undefined, { myReports: () => Promise.resolve(mine) })
    await waitFor(() => expect(screen.getByTestId('report-news')).toHaveTextContent(/^1$/))
    expect(calls('myReportsSeen')).toEqual([])
    // It opens on them: that is what the player comes for.
    await user.click(entry('There is news of your report'))
    const [crashed, fixed] = items()
    expect(crashed).toHaveTextContent('Report no. 21 2 hours ago Looking into it A crash, nothing written')
    expect(fixed).toHaveTextContent('Report no. 16 2 hours ago Fixed in 2.2.2 driving at night Found it.')
    expect(within(fixed!).getByText('A=1').tagName).toBe('CODE')
    expect(fixed!.querySelector('.answer')!.textContent).toContain('there <b>now</b>')
    expect(calls('myReportsSeen').length).toBeGreaterThan(0)
    await user.click(button('Close'))
    expect(screen.queryByTestId('report-news')).not.toBeInTheDocument()
    // Then a new one comes first, with the others beside it.
    await user.click(entry())
    await user.click(button('No, it is another problem'))
    expect(screen.getByRole('textbox', { name: /What were you doing\?/ })).toBeInTheDocument()
    await user.click(screen.getByRole('radio', { name: 'My reports' }))
    expect(items()).toHaveLength(2)
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
    expect(calls('sendReport')).toEqual([])
  })

  test('the player replies in a report, with the log of the last game, and not where it is fixed in a later version', async () => {
    const mine = [
      report(18, { state: 'fixed', version: '2.2.3', answer: 'Fixed in 2.2.3.' }),
      report(17, { state: 'answered', answer: 'Does it do it without mods?' }),
      report(16, { state: 'dev' }),
      report(15, { state: 'answered', answer: 'Of a launcher before', key: '' }),
    ]
    const went: string[] = ['many', 'sent', 'sent']
    await start(undefined, {
      myReports: () => Promise.resolve(mine),
      writeBack: () => Promise.resolve({ kind: went.shift() as 'sent' }),
    })
    await user.click(entry())
    await user.click(await screen.findByRole('radio', { name: 'My reports' }))
    expect(within(dialog()!).getAllByRole('button', { name: 'Reply' })).toHaveLength(2)
    await user.click(within(items()[1]!).getByRole('button', { name: 'Reply' }))
    expect(screen.getByRole('dialog', { name: 'Report no. 17, continued' })).toBeInTheDocument()
    expect(dialog()!).toHaveTextContent('Does it do it without mods?')
    expect(dialog()!).toHaveTextContent('Put it on imgbb.com and paste the link here.')
    const words = screen.getByRole('textbox', { name: /What happened since\?/ })
    expect(words).toHaveFocus()
    await user.type(words, 'Yes, the same')
    await user.click(button('Send'))
    await waitFor(() => expect(status()).toHaveTextContent('several'))
    expect(words).toHaveValue('Yes, the same')
    await user.click(button('Try again'))
    await waitFor(() => expect(status()).toHaveTextContent('Added to report no. 17'))
    await user.click(screen.getByRole('radio', { name: 'My reports' }))
    expect(items()[1]).toHaveTextContent('You Yes, the same')
    expect(items()[1]).toHaveTextContent('Looking into it')
    // Again, in words alone.
    await user.click(within(items()[2]!).getByRole('button', { name: 'Reply' }))
    await user.click(screen.getByRole('switch', { name: 'Send the log of the last game along' }))
    expect(button('Send')).toBeDisabled()
    await user.type(screen.getByRole('textbox'), 'And at night')
    await user.click(button('Send'))
    await waitFor(() => expect(status()).toHaveTextContent('Added to report no. 16'))
    expect(calls('writeBack')).toEqual([
      [17, 'Does it do it without mods?', 'Yes, the same', true],
      [17, 'Does it do it without mods?', 'Yes, the same', true],
      [16, '', 'And at night', false],
    ])
    expect(calls('sendReport')).toEqual([])
  })

  test('a crash like one already reported is offered to go into that report, and is not offered again', async () => {
    const mine = [report(21), report(20, { bug: made.bug, crash: true, about: '' }), report(3, { key: '' })]
    await start(undefined, {
      myReports: () => Promise.resolve(mine),
      writeBack: () => Promise.resolve({ kind: 'sent' }),
    })
    crash()
    await user.click(offer()!)
    await waitFor(() =>
      expect(within(dialog()!).getAllByRole('button', { name: /^Go on with/ })[0]).toHaveTextContent('no. 20'),
    )
    expect(within(dialog()!).queryByRole('textbox')).not.toBeInTheDocument()
    await user.click(within(dialog()!).getAllByRole('button', { name: /^Go on with/ })[0]!)
    // Not that one after all: asked again.
    await user.click(button('Not this report'))
    await user.click(within(dialog()!).getAllByRole('button', { name: /^Go on with/ })[0]!)
    await waitFor(() => expect(button('Send')).toBeEnabled())
    await user.click(button('Send'))
    await waitFor(() => expect(status()).toHaveTextContent('Added to report no. 20'))
    expect(calls('writeBack')).toEqual([[20, '', '', true]])
    await user.click(button('Close'))
    expect(offer()).not.toBeInTheDocument()
  })

  test('the top bar says it when the team wrote, not when a report only moved on', async () => {
    await start(undefined, { myReports: () => Promise.resolve([report(16, { news: true, answer: 'Which card?' })]) })
    await waitFor(() => expect(entry('There is news of your report')).toHaveTextContent('The team replied'))
    cleanup()
    await start(undefined, { myReports: () => Promise.resolve([report(16, { news: true, state: 'dev' })]) })
    await waitFor(() => expect(entry('There is news of your report')).toHaveTextContent('Bug?'))
  })

  test('a player the team takes no more from reads why, as the window opens or after the press of Send', async () => {
    let said: string | null = null
    await start(undefined, {
      reportsBlocked: () => Promise.resolve(said),
      sendReport: () => Promise.resolve({ kind: 'banned', said: 'Come and talk to us.' }),
    })
    await user.click(entry())
    await waitFor(() => expect(button('Send')).toBeEnabled())
    await user.type(screen.getByRole('textbox'), 'hello')
    await user.click(button('Send'))
    expect(await screen.findByRole('dialog', { name: 'You can no longer send reports' })).toHaveTextContent('Come and talk to us.')
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
    await user.click(button('Close'))
    said = ''
    crash()
    await user.click(offer()!)
    expect(await screen.findByRole('dialog', { name: 'You can no longer send reports' })).toHaveTextContent(
      'For anything else, come to our Discord.',
    )
    expect(within(dialog()!).queryByRole('button', { name: 'Send' })).not.toBeInTheDocument()
    await user.click(button('Discord'))
    expect(calls('openLink')).toHaveLength(1)
  })

  test('which reports can be added to, and which are offered', () => {
    const fixed = report(5, { state: 'fixed', version: '2.2.10' })
    expect(['', '2.2.9', '2.2.10', '2.3.0'].map((v) => canWriteBack(fixed, v))).toEqual([false, false, true, true])
    const now = Date.now() / 1000
    const old = report(4, { sentAt: now - 15 * 24 * 3600 })
    const offered = (bug: string) =>
      toGoOnWith([report(9), report(8), report(7), report(6, { bug: 'x', sentAt: 9 + now - 1e6 }), old, fixed], bug, '2.2.9', now)
    expect(offered('manual').map((one) => one.number)).toEqual([9, 8, 7])
    expect(offered('x')[0]!.number).toBe(6)
  })

  test('one just sent is among them', async () => {
    const mine: MyReport[] = []
    await start(
      { kind: 'sent', number: 22 },
      {
        myReports: () => Promise.resolve([...mine]),
      },
    )
    await user.click(entry())
    await waitFor(() => expect(button('Send')).toBeEnabled())
    mine.push(report(22))
    await user.click(button('Send'))
    await waitFor(() =>
      expect(status()).toHaveTextContent('Thank you, report no. 22 You will see here where we are with it'),
    )
    await user.click(await screen.findByRole('radio', { name: 'My reports' }))
    expect(items()[0]).toHaveTextContent('Report no. 22')
  })

  test('the window on a crash is about that crash, and has the others beside it once it left', async () => {
    const mine = [report(16, { news: true })]
    await start({ kind: 'sent', number: 23 }, { myReports: () => Promise.resolve([...mine]) })
    crash()
    await user.click(offer()!)
    await user.click(button('No, it is another problem'))
    await waitFor(() => expect(button('Send')).toBeEnabled())
    expect(within(dialog()!).queryByRole('radio')).not.toBeInTheDocument()
    expect(screen.getByRole('textbox', { name: /What were you doing\?/ })).toBeInTheDocument()
    mine.unshift(report(23, { about: '', crash: true }))
    await user.click(button('Send'))
    await user.click(await screen.findByRole('radio', { name: 'My reports' }))
    expect(items()[0]).toHaveTextContent('Report no. 23')
    expect(items()[0]).toHaveTextContent('A crash, nothing written')
  })

  test('an answer is Discord’s bold and code, and text', () => {
    expect(pieces('a **b** `c d` **e\nf** ``')).toEqual([
      { kind: 'text', text: 'a ' },
      { kind: 'bold', text: 'b' },
      { kind: 'text', text: ' ' },
      { kind: 'code', text: 'c d' },
      { kind: 'text', text: ' **e\nf** ``' },
    ])
  })
})

test('what the player writes is cleaned as the relay would', () => {
  expect(written(' a`b\r\nc\u202ed\u0007 ', false)).toBe("a'b c d")
  expect(written('a\r\nb\u0007c', true)).toBe('a\nb c')
  expect(reportText({ ...made, pc: '', log: '' }, '  ')).not.toMatch(/said|pc|log/)
})

test('the mock sends nothing anywhere: its answer is the scenario’s', async () => {
  const seen: unknown[] = []
  const fetched = globalThis.fetch
  globalThis.fetch = ((...args: unknown[]) => {
    seen.push(args)
    return Promise.reject(new Error('no network'))
  }) as typeof fetch
  try {
    const { commands } = testBackend({ scenario: 'report-many' }).backend
    expect(await commands.sendReport('')).toEqual({ kind: 'many' })
    expect(seen).toEqual([])
  } finally {
    globalThis.fetch = fetched
  }
})
