import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import { flushSync, tick } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import { i18n } from '../../lib/i18n/index.svelte'
import { testBackend } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'
import type { Stores } from '../../lib/state/stores'
import { OVERSCAN, ROW_HEIGHT } from './LogView.svelte'

function env(reduced: boolean): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer: () => () => {},
    listen: () => () => {},
    visible: () => true,
    focused: () => Promise.resolve(true),
    onFocusChanged: () => Promise.resolve(() => {}),
    reducedMotion: () => ({ matches: reduced, onChange: () => () => {} }),
    minimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
  }
}

/** jsdom has no layout: the scroll box is 360 px tall and keeps the scrollTop it is given (a browser clamps it). */
const VIEW = 360
const scrollTops = new WeakMap<Element, number>()
const scrollTo = vi.fn()

let stores: Stores
let backend: ReturnType<typeof testBackend>

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  // PC SETUP was opened once on this PC already: the app starts on PLAY (the first opening has its own tests).
  localStorage.setItem('mandy.setupSeen', '1')
  scrollTo.mockReset()
  Object.defineProperty(HTMLElement.prototype, 'clientHeight', {
    configurable: true,
    get(this: HTMLElement) {
      return this.classList.contains('log') ? VIEW : 0
    },
  })
  Object.defineProperty(HTMLElement.prototype, 'scrollTop', {
    configurable: true,
    get(this: HTMLElement) {
      return scrollTops.get(this) ?? 0
    },
    set(this: HTMLElement, value: number) {
      scrollTops.set(this, value)
    },
  })
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { configurable: true, value: scrollTo })
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
  Reflect.deleteProperty(HTMLElement.prototype, 'clientHeight')
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTop')
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo')
})

/** The app on a test backend, on its Console page (the intro is skipped when motion is on). */
async function open(reduced = true) {
  backend = testBackend()
  render(App, {
    backend: backend.backend,
    motionEnv: env(reduced),
    onready: (s: Stores) => {
      stores = s
    },
  })
  const tab = await screen.findByRole('tab', { name: 'Console' })
  if (!reduced) await fireEvent.pointerDown(screen.getByTestId('intro'))
  await fireEvent.click(tab)
  await screen.findByRole('heading', { name: 'Console' })
}

const lines = (n: number, text = 'line', source = 'stdout') =>
  Array.from({ length: n }, (_, i) => ({ source, text: `${text} ${i}` }))

const logBox = () => screen.getByTestId('console-log')
const rows = () => within(logBox()).queryAllByTestId('log-row')
/** The largest scrollTop for `count` rows in the 360 px box: the list's height (10 px of padding on each side) less the view. */
const bottom = (count: number) => count * ROW_HEIGHT + 2 * 10 - VIEW

/** Moves the scroll box and tells the component, as the browser's scroll event would. */
async function scrollTo_(top: number) {
  scrollTops.set(logBox(), top)
  await fireEvent.scroll(logBox())
}

async function append(batch: { source: string; text: string }[], kind: 'play' | 'shaders' | null = 'play') {
  stores.console.append(batch, kind)
  await tick()
}

describe('head', () => {
  test('the page title sits in a word mask, so it can rise as the mockup does', async () => {
    await open()
    const heading = screen.getByRole('heading', { level: 2, name: 'Console' })
    expect([...heading.querySelectorAll('.w > span')].map((w) => w.textContent)).toEqual(['Console'])
  })
})

describe('virtual list', () => {
  test('8000 lines in a 360 px view render at most ceil(360 / rowHeight) + 2 x overscan rows', async () => {
    await open()
    await append(lines(8000))
    expect(stores.console.lines).toHaveLength(8000)
    const bound = Math.ceil(VIEW / ROW_HEIGHT) + 2 * OVERSCAN
    expect(rows().length).toBeGreaterThan(0)
    expect(rows().length).toBeLessThanOrEqual(bound)
  })

  test('scrolled to the middle, the rows around that position are drawn and the first ones are not', async () => {
    await open()
    await append(lines(8000))
    await scrollTo_(10 + 4000 * ROW_HEIGHT)
    const texts = rows().map((r) => r.textContent ?? '')
    expect(texts.some((x) => x.includes('line 4000'))).toBe(true)
    expect(texts.some((x) => x.includes('line 3999'))).toBe(true)
    expect(texts.some((x) => /line 0\b/.test(x))).toBe(false)
    expect(texts.some((x) => x.includes('line 7999'))).toBe(false)
    expect(rows().length).toBeLessThanOrEqual(Math.ceil(VIEW / ROW_HEIGHT) + 2 * OVERSCAN)
  })

  test('the spacers keep the height of the whole list', async () => {
    await open()
    await append(lines(500))
    await scrollTo_(10 + 200 * ROW_HEIGHT)
    const content = logBox().firstElementChild as HTMLElement
    const heights = [...content.children]
      .filter((c) => !c.matches('[data-testid="log-row"]'))
      .map((c) => parseFloat((c as HTMLElement).style.height))
    const drawn = rows().length
    expect(heights.reduce((a, b) => a + b, 0) + drawn * ROW_HEIGHT).toBe(500 * ROW_HEIGHT)
  })

  test('a row is one line: time, source and text', async () => {
    await open()
    await append([{ source: 'stdout', text: 'hello world' }])
    const row = rows()[0]!
    expect(row.children).toHaveLength(3)
    expect(row.children[0]).toHaveTextContent(/^\d\d:\d\d:\d\d$/)
    expect(row.children[1]).toHaveTextContent('Game')
    expect(row.children[2]).toHaveTextContent('hello world')
    expect(row).toHaveClass('game')
  })

  test('launcher and error lines carry their own source and tone', async () => {
    await open()
    await append([
      { source: 'launcher', text: 'Mandy started' },
      { source: 'stderr', text: 'panicked at main' },
    ])
    const [sys, err] = rows()
    expect(sys).toHaveClass('sys')
    expect(sys!.children[1]).toHaveTextContent('Mandy')
    expect(err).toHaveClass('err')
    expect(err!.children[1]).toHaveTextContent('Error')
  })
})

describe('filters', () => {
  async function mixed() {
    await open()
    await append([
      { source: 'launcher', text: 'Mandy started' },
      { source: 'stdout', text: 'game one' },
      { source: 'stdout', text: 'game two' },
      { source: 'stdout', text: 'PROGRESS 5/10' },
      { source: 'stderr', text: 'failed to open' },
    ])
  }

  test('the pills show the store counts', async () => {
    await mixed()
    const c = stores.console.counts
    expect(c).toEqual({ all: 5, game: 2, shaders: 1, errors: 1 })
    expect(screen.getByRole('button', { name: /^All\s*5$/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /^Game\s*2$/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /^Shaders\s*1$/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /^Errors\s*1$/ })).toBeInTheDocument()
  })

  test('the summary says how many lines the buffer holds', async () => {
    await mixed()
    expect(screen.getByText('5 lines')).toBeInTheDocument()
  })

  test('one line is singular', async () => {
    await open()
    await append(lines(1))
    expect(screen.getByText('1 line')).toBeInTheDocument()
  })

  test('a pill filters the log and is pressed', async () => {
    await mixed()
    expect(screen.getByRole('button', { name: /^All/ })).toHaveAttribute('aria-pressed', 'true')
    await fireEvent.click(screen.getByRole('button', { name: /^Game/ }))
    expect(stores.console.filter).toBe('game')
    expect(rows().map((r) => r.children[2]!.textContent)).toEqual(['game one', 'game two'])
    expect(screen.getByRole('button', { name: /^Game/ })).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('button', { name: /^All/ })).toHaveAttribute('aria-pressed', 'false')
    await fireEvent.click(screen.getByRole('button', { name: /^Errors/ }))
    expect(rows().map((r) => r.children[2]!.textContent)).toEqual(['failed to open'])
  })
})

describe('follow', () => {
  test('with follow on, an append scrolls to the bottom', async () => {
    await open()
    await append(lines(500))
    expect(logBox().scrollTop).toBe(bottom(500))
    await append(lines(3, 'more'))
    expect(logBox().scrollTop).toBe(bottom(503))
    expect(screen.queryByRole('button', { name: /Jump to latest/ })).not.toBeInTheDocument()
  })

  test('scrolled up 100 px, an append keeps the position and shows "Jump to latest"', async () => {
    await open()
    await append(lines(500))
    const up = bottom(500) - 100
    await scrollTo_(up)
    expect(screen.getByRole('button', { name: /Jump to latest/ })).toBeInTheDocument()
    await append(lines(3, 'more'))
    expect(logBox().scrollTop).toBe(up)
    expect(screen.getByRole('button', { name: /Jump to latest/ })).toBeInTheDocument()
  })

  test('within 30 px of the bottom still follows; 31 px away does not', async () => {
    await open()
    await append(lines(500))
    await scrollTo_(bottom(500) - 29)
    await append(lines(1, 'a'))
    expect(logBox().scrollTop).toBe(bottom(501))
    await scrollTo_(bottom(501) - 31)
    await append(lines(1, 'b'))
    expect(logBox().scrollTop).toBe(bottom(501) - 31)
  })

  test('with the switch off an append does not move the view', async () => {
    await open()
    await append(lines(500))
    await fireEvent.click(screen.getByRole('switch', { name: 'Follow new lines' }))
    expect(stores.console.follow).toBe(false)
    const before = logBox().scrollTop
    await append(lines(3, 'more'))
    expect(logBox().scrollTop).toBe(before)
    expect(screen.getByRole('button', { name: /Jump to latest/ })).toBeInTheDocument()
  })

  test('the follow switch is on at first and is named "Follow new lines"', async () => {
    await open()
    expect(screen.getByRole('switch', { name: 'Follow new lines' })).toHaveAttribute('aria-checked', 'true')
  })

  test('"Jump to latest" goes to the end: instantly when motion is off', async () => {
    await open()
    await append(lines(500))
    await scrollTo_(0)
    await fireEvent.click(screen.getByRole('button', { name: /Jump to latest/ }))
    expect(scrollTo).toHaveBeenCalledWith({ top: bottom(500), behavior: 'auto' })
  })

  test('"Jump to latest" scrolls smoothly when motion is on', async () => {
    await open(false)
    await append(lines(500))
    await scrollTo_(0)
    await fireEvent.click(screen.getByRole('button', { name: /Jump to latest/ }))
    expect(scrollTo).toHaveBeenCalledWith({ top: bottom(500), behavior: 'smooth' })
  })

  test('lines arriving while "Jump to latest" is still scrolling are followed to the new end', async () => {
    await open(false)
    await append(lines(500))
    await scrollTo_(0)
    await fireEvent.click(screen.getByRole('button', { name: /Jump to latest/ }))
    scrollTo.mockClear()
    await append(lines(3, 'more'))
    expect(scrollTo).toHaveBeenLastCalledWith({ top: bottom(503), behavior: 'smooth' })
  })

  test('once the jump has arrived, appends follow as usual and start no scroll of their own', async () => {
    await open(false)
    await append(lines(500))
    await scrollTo_(0)
    await fireEvent.click(screen.getByRole('button', { name: /Jump to latest/ }))
    await scrollTo_(bottom(500))
    scrollTo.mockClear()
    await append(lines(3, 'more'))
    expect(scrollTo).not.toHaveBeenCalled()
    expect(logBox().scrollTop).toBe(bottom(503))
  })

  test('a wheel turn during the jump takes the view back: the next lines do not pull it down', async () => {
    await open(false)
    await append(lines(500))
    await scrollTo_(0)
    await fireEvent.click(screen.getByRole('button', { name: /Jump to latest/ }))
    await fireEvent.wheel(logBox(), { deltaY: -120 })
    scrollTo.mockClear()
    await append(lines(3, 'more'))
    expect(scrollTo).not.toHaveBeenCalled()
  })

  test('an append never starts a smooth scroll', async () => {
    await open(false)
    await append(lines(500))
    await append(lines(2, 'more'))
    expect(scrollTo).not.toHaveBeenCalled()
  })
})

describe('the log region', () => {
  test('is a log named for readers, silent (the lines are many) and reachable by keyboard for scrolling', async () => {
    await open()
    const box = screen.getByRole('log', { name: 'Console log' })
    expect(box).toBe(logBox())
    expect(box).toHaveAttribute('aria-live', 'off')
    expect(box).toHaveAttribute('tabindex', '0')
  })

  test('a row is as tall as ROW_HEIGHT says (one number for the script and the layout)', async () => {
    await open()
    await append(lines(3))
    for (const row of rows()) expect(row.style.height).toBe(`${ROW_HEIGHT}px`)
  })
})

describe('the buffer in the view', () => {
  /** The app on another page, with lines already in the buffer, then the Console page opened. */
  async function openFilled(n: number) {
    backend = testBackend()
    render(App, {
      backend: backend.backend,
      motionEnv: env(true),
      onready: (s: Stores) => {
        stores = s
      },
    })
    const tab = await screen.findByRole('tab', { name: 'Console' })
    stores.console.append(lines(n), 'play')
    await fireEvent.click(tab)
    await screen.findByRole('heading', { name: 'Console' })
  }

  test('a page opened on a buffer that is already full starts at its end, with no jump button', async () => {
    await openFilled(500)
    expect(logBox().scrollTop).toBe(bottom(500))
    expect(rows().at(-1)!.children[2]).toHaveTextContent('line 499')
    expect(screen.queryByRole('button', { name: /Jump to latest/ })).not.toBeInTheDocument()
    expect(rows().length).toBeLessThanOrEqual(Math.ceil(VIEW / ROW_HEIGHT) + 2 * OVERSCAN)
  })

  test('a filter picked while scrolled up shows the end of the new list', async () => {
    await open()
    await append(Array.from({ length: 600 }, (_, i) => ({ source: i % 2 ? 'stdout' : 'launcher', text: `line ${i}` })))
    await scrollTo_(10 + 100 * ROW_HEIGHT)
    expect(screen.getByRole('button', { name: /Jump to latest/ })).toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: /^Game/ }))
    expect(stores.console.visible).toHaveLength(300)
    expect(logBox().scrollTop).toBe(bottom(300))
    expect(rows().at(-1)!.children[2]).toHaveTextContent('line 599')
    expect(screen.queryByRole('button', { name: /Jump to latest/ })).not.toBeInTheDocument()
  })

  test('at the 8000 cap, lines that arrive while scrolled up drop the oldest ones and leave the view where it is', async () => {
    await open()
    await append(lines(8000))
    const up = 10 + 4000 * ROW_HEIGHT
    await scrollTo_(up)
    await append(lines(100, 'late'))
    expect(stores.console.lines).toHaveLength(8000)
    expect(stores.console.lines[0]!.text).toBe('line 100')
    expect(logBox().scrollTop).toBe(up)
    expect(screen.getByRole('button', { name: /Jump to latest/ })).toBeInTheDocument()
    const texts = rows().map((r) => r.children[2]!.textContent ?? '')
    expect(texts.length).toBeLessThanOrEqual(Math.ceil(VIEW / ROW_HEIGHT) + 2 * OVERSCAN)
    // what is drawn is a run of consecutive lines of the capped buffer (no gap, no stale row)
    const first = Number(/line (\d+)/.exec(texts[0]!)![1])
    expect(texts).toEqual(texts.map((_, i) => `line ${first + i}`))
    expect(first).toBeGreaterThanOrEqual(100)
  })
})

describe('new rows', () => {
  test('rows appended while motion is on carry the lin entrance; the older ones do not', async () => {
    await open(false)
    await append(lines(2, 'old'))
    await append(lines(1, 'fresh'))
    const all = rows()
    expect(all).toHaveLength(3)
    expect(all[2]).toHaveClass('new')
    expect(all[0]).not.toHaveClass('new')
  })

  test('with motion off no row animates', async () => {
    await open(true)
    await append(lines(2, 'old'))
    await append(lines(1, 'fresh'))
    for (const row of rows()) expect(row).not.toHaveClass('new')
  })

  test('the entrance class is gone once the entrance is over', async () => {
    await open(false)
    await append(lines(1, 'old'))
    vi.useFakeTimers()
    await append(lines(1, 'fresh'))
    expect(rows()[1]).toHaveClass('new')
    await vi.advanceTimersByTimeAsync(500)
    flushSync()
    expect(rows()[1]).not.toHaveClass('new')
  })
})

describe('buttons', () => {
  test('Copy calls copyVisible and reads "Copied" for 1.4 s', async () => {
    await open()
    const copy = vi.spyOn(stores.console, 'copyVisible').mockResolvedValue()
    vi.useFakeTimers()
    await fireEvent.click(screen.getByRole('button', { name: 'Copy' }))
    await vi.advanceTimersByTimeAsync(0)
    expect(copy).toHaveBeenCalledOnce()
    expect(screen.getByRole('button', { name: 'Copied' })).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(1399)
    expect(screen.getByRole('button', { name: 'Copied' })).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(1)
    expect(screen.getByRole('button', { name: 'Copy' })).toBeInTheDocument()
  })

  test('a second Copy inside the 1.4 s starts the time over', async () => {
    await open()
    vi.spyOn(stores.console, 'copyVisible').mockResolvedValue()
    vi.useFakeTimers()
    await fireEvent.click(screen.getByRole('button', { name: 'Copy' }))
    await vi.advanceTimersByTimeAsync(1000)
    await fireEvent.click(screen.getByRole('button', { name: 'Copied' }))
    await vi.advanceTimersByTimeAsync(1000)
    expect(screen.getByRole('button', { name: 'Copied' })).toBeInTheDocument()
    await vi.advanceTimersByTimeAsync(400)
    expect(screen.getByRole('button', { name: 'Copy' })).toBeInTheDocument()
  })

  test('a clipboard that refuses gives an error notice and no "Copied"', async () => {
    await open()
    vi.spyOn(stores.console, 'copyVisible').mockRejectedValue(new Error('denied'))
    await fireEvent.click(screen.getByRole('button', { name: 'Copy' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'denied' })
    expect(screen.getByRole('button', { name: 'Copy' })).toBeInTheDocument()
  })

  test('Clear empties the buffer and shows the empty state', async () => {
    await open()
    await append(lines(5))
    await fireEvent.click(screen.getByRole('button', { name: 'Clear' }))
    expect(stores.console.lines).toHaveLength(0)
    expect(rows()).toHaveLength(0)
    expect(screen.getByText(/^Nothing here yet\./)).toBeInTheDocument()
    expect(screen.getByText('0 lines')).toBeInTheDocument()
  })

  test('the empty state also shows for a filter nothing matches', async () => {
    await open()
    await append(lines(5))
    await fireEvent.click(screen.getByRole('button', { name: /^Errors/ }))
    expect(rows()).toHaveLength(0)
    expect(screen.getByText(/^Nothing here yet\./)).toBeInTheDocument()
  })

  test('Open logs folder calls setup.openLogs()', async () => {
    await open()
    const spy = vi.spyOn(stores.setup, 'openLogs')
    await fireEvent.click(screen.getByRole('button', { name: 'Open logs folder' }))
    expect(spy).toHaveBeenCalledOnce()
    expect(backend.calls.openLogs).toHaveLength(1)
  })

  test('if openLogs rejects, the message shows as an error notice', async () => {
    await open()
    vi.spyOn(stores.setup, 'openLogs').mockRejectedValue(new Error('no folder'))
    await fireEvent.click(screen.getByRole('button', { name: 'Open logs folder' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error', body: 'no folder' })
  })
})

describe('language', () => {
  test('the page speaks French', async () => {
    backend = testBackend({ bootstrap: (boot) => ({ ...boot, config: { ...boot.config, language: 'fr' } }) })
    render(App, {
      backend: backend.backend,
      motionEnv: env(true),
      onready: (s: Stores) => {
        stores = s
      },
    })
    await fireEvent.click(await screen.findByRole('tab', { name: 'Console' }))
    await screen.findByRole('heading', { name: 'Console' })
    expect(screen.getByRole('button', { name: 'Copier' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Effacer' })).toBeInTheDocument()
    expect(screen.getByRole('switch', { name: 'Suivre les nouvelles lignes' })).toBeInTheDocument()
  })
})
