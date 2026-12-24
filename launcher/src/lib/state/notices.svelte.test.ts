import { afterEach, describe, expect, test, vi } from 'vitest'
import { NoticeStore } from './notices.svelte'

test('push returns an id and the notice is listed with it', () => {
  const store = new NoticeStore()
  const id = store.push({ tone: 'info', title: 'Saved' })
  expect(typeof id).toBe('string')
  expect(store.items).toEqual([{ id, tone: 'info', title: 'Saved' }])
})

test('two notices get two ids, in the order they came', () => {
  const store = new NoticeStore()
  const a = store.push({ tone: 'warn', title: 'A', body: 'text' })
  const b = store.push({ tone: 'error', title: 'B' })
  expect(a).not.toBe(b)
  expect(store.items.map((n) => n.id)).toEqual([a, b])
  expect(store.items[0]?.body).toBe('text')
})

test('withdraw takes away the notice with a key, and nothing else', () => {
  const store = new NoticeStore()
  store.push({ tone: 'warn', title: 'A', key: 'a' })
  const b = store.push({ tone: 'warn', title: 'B' })
  store.withdraw('b')
  expect(store.items).toHaveLength(2)
  store.withdraw('a')
  expect(store.items.map((n) => n.id)).toEqual([b])
})

test('dismiss removes that notice only; an unknown id changes nothing', () => {
  const store = new NoticeStore()
  const a = store.push({ tone: 'info', title: 'A' })
  const b = store.push({ tone: 'info', title: 'B' })
  store.dismiss('nope')
  expect(store.items).toHaveLength(2)
  store.dismiss(a)
  expect(store.items.map((n) => n.id)).toEqual([b])
})

test('what the stores raise (tone, title, optional body) is accepted as is', () => {
  const store = new NoticeStore()
  const notify: (n: { tone: 'info' | 'warn' | 'error'; title: string; body?: string }) => void = (n) =>
    void store.push(n)
  notify({ tone: 'error', title: 'Failed', body: 'why' })
  expect(store.items[0]).toMatchObject({ tone: 'error', title: 'Failed', body: 'why' })
})

test('dismiss calls the notice’s ondismiss, once, after removing it; a dismiss of an unknown id calls nothing', () => {
  const store = new NoticeStore()
  const seen: number[] = []
  const id = store.push({ tone: 'error', title: 'A', ondismiss: () => seen.push(store.items.length) })
  store.dismiss('nope')
  expect(seen).toEqual([])
  store.dismiss(id)
  store.dismiss(id)
  expect(seen).toEqual([0])
})

test('a notice with a key replaces the one on screen with that key (shown again, newest last); other notices stay', () => {
  const store = new NoticeStore()
  const a = store.push({ tone: 'warn', title: 'Wait (first)', key: 'wait' })
  const b = store.push({ tone: 'info', title: 'Other' })
  const c = store.push({ tone: 'warn', title: 'Wait (second)', key: 'wait' })
  expect(c).not.toBe(a)
  expect(store.items.map((n) => [n.id, n.title])).toEqual([
    [b, 'Other'],
    [c, 'Wait (second)'],
  ])
})

describe('information goes by itself; warnings, errors and buttons wait for the player', () => {
  afterEach(() => vi.useRealTimers())

  test('an information notice without a button goes after 6 s, as its cross would take it (ondismiss once)', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const seen: string[] = []
    store.push({ tone: 'info', title: 'Copied', ondismiss: () => seen.push('gone') })
    vi.advanceTimersByTime(5999)
    expect(store.items.map((n) => n.title)).toEqual(['Copied'])
    vi.advanceTimersByTime(1)
    expect(store.items).toEqual([])
    expect(seen).toEqual(['gone'])
  })

  test.each([
    ['a warning', { tone: 'warn' as const, title: 'Careful' }],
    ['an error', { tone: 'error' as const, title: 'Failed' }],
    [
      'information with a button',
      { tone: 'info' as const, title: 'Saved', actions: [{ label: 'Open', onclick: () => {} }] },
    ],
  ])('%s stays until dismissed', (_what, notice) => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    store.push(notice)
    vi.advanceTimersByTime(10 * 60_000)
    expect(store.items.map((n) => n.title)).toEqual([notice.title])
    expect(vi.getTimerCount()).toBe(0)
  })

  test('a notice dismissed before its time leaves no timer behind', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const id = store.push({ tone: 'info', title: 'Copied' })
    expect(vi.getTimerCount()).toBe(1)
    store.dismiss(id)
    expect(vi.getTimerCount()).toBe(0)
  })

  test('destroy stops every notice’s timer', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    store.push({ tone: 'info', title: 'A' })
    store.push({ tone: 'info', title: 'B' })
    store.destroy()
    expect(vi.getTimerCount()).toBe(0)
  })
})

describe('a notice being read keeps its time: the pointer over it or the focus in it holds the 6 s', () => {
  afterEach(() => vi.useRealTimers())

  test('held by the pointer it stays; once the pointer leaves it has a fresh 6 s', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const id = store.push({ tone: 'info', title: 'Copied' })
    vi.advanceTimersByTime(5000)
    store.hold(id, 'pointer')
    vi.advanceTimersByTime(60_000)
    expect(store.items.map((n) => n.id)).toEqual([id])
    store.release(id, 'pointer')
    vi.advanceTimersByTime(5999)
    expect(store.items.map((n) => n.id)).toEqual([id])
    vi.advanceTimersByTime(1)
    expect(store.items).toEqual([])
  })

  test('held by the pointer and the focus, it waits until both have left', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const id = store.push({ tone: 'info', title: 'Copied' })
    store.hold(id, 'pointer')
    store.hold(id, 'focus')
    store.release(id, 'pointer')
    vi.advanceTimersByTime(60_000)
    expect(store.items.map((n) => n.id)).toEqual([id])
    store.release(id, 'focus')
    vi.advanceTimersByTime(6000)
    expect(store.items).toEqual([])
  })

  test('a hold or release said twice counts once', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const id = store.push({ tone: 'info', title: 'Copied' })
    store.hold(id, 'pointer')
    store.hold(id, 'pointer')
    store.release(id, 'pointer')
    expect(vi.getTimerCount()).toBe(1)
    store.release(id, 'pointer')
    expect(vi.getTimerCount()).toBe(1)
    vi.advanceTimersByTime(6000)
    expect(store.items).toEqual([])
  })

  test('a warning, an error, or a notice already gone keeps no timer, held or not', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const warn = store.push({ tone: 'warn', title: 'Restart Windows' })
    store.hold(warn, 'pointer')
    store.release(warn, 'pointer')
    store.hold('notice-404', 'focus')
    store.release('notice-404', 'focus')
    expect(vi.getTimerCount()).toBe(0)
    expect(store.items.map((n) => n.id)).toEqual([warn])
  })
})

describe('the same text twice is one notice', () => {
  afterEach(() => vi.useRealTimers())

  test('"Copied" twice shows one "Copied", the newest (shown again, its 6 s counted again)', () => {
    vi.useFakeTimers()
    const store = new NoticeStore()
    const first = store.push({ tone: 'info', title: 'Copied' })
    vi.advanceTimersByTime(5000)
    const second = store.push({ tone: 'info', title: 'Copied' })
    expect(store.items.map((n) => n.id)).toEqual([second])
    expect(second).not.toBe(first)
    vi.advanceTimersByTime(5000)
    expect(store.items.map((n) => n.id)).toEqual([second])
    vi.advanceTimersByTime(1000)
    expect(store.items).toEqual([])
  })

  test('the same title with another body, or another tone, is another notice', () => {
    const store = new NoticeStore()
    store.push({ tone: 'error', title: 'Failed', body: 'disk full' })
    store.push({ tone: 'error', title: 'Failed', body: 'access denied' })
    store.push({ tone: 'warn', title: 'Failed', body: 'access denied' })
    store.push({ tone: 'error', title: 'Failed', body: 'disk full' })
    expect(store.items.map((n) => [n.tone, n.body])).toEqual([
      ['error', 'access denied'],
      ['warn', 'access denied'],
      ['error', 'disk full'],
    ])
  })

  test('an unkeyed text does not take away a keyed notice that says the same', () => {
    const store = new NoticeStore()
    store.push({ tone: 'warn', title: 'Wait', key: 'wait' })
    store.push({ tone: 'warn', title: 'Wait' })
    expect(store.items).toHaveLength(2)
  })
})

describe('the column holds 4 notices', () => {
  test('a fifth takes the oldest away (its ondismiss is called: it left the screen)', () => {
    const store = new NoticeStore()
    const seen: string[] = []
    for (const title of ['1', '2', '3', '4', '5']) {
      store.push({ tone: 'error', title, ondismiss: () => seen.push(title) })
    }
    expect(store.items.map((n) => n.title)).toEqual(['2', '3', '4', '5'])
    expect(seen).toEqual(['1'])
  })

  test.each<[string, ['info' | 'warn' | 'error', string][], ['info' | 'warn' | 'error', string], string[]]>([
    [
      'the oldest information goes first, before any warning or error',
      [
        ['error', 'e1'],
        ['info', 'i1'],
        ['warn', 'w1'],
        ['info', 'i2'],
      ],
      ['error', 'e2'],
      ['e1', 'w1', 'i2', 'e2'],
    ],
    [
      'information alone on screen: the oldest information',
      [
        ['info', 'i1'],
        ['info', 'i2'],
        ['info', 'i3'],
        ['info', 'i4'],
      ],
      ['info', 'i5'],
      ['i2', 'i3', 'i4', 'i5'],
    ],
    [
      'only warnings and errors on screen: the oldest of them, even for an information',
      [
        ['warn', 'w1'],
        ['error', 'e1'],
        ['warn', 'w2'],
        ['error', 'e2'],
      ],
      ['info', 'i1'],
      ['e1', 'w2', 'e2', 'i1'],
    ],
  ])('a fifth notice: %s', (_case, before, [tone, title], after) => {
    const store = new NoticeStore()
    for (const [t, title] of before) store.push({ tone: t, title })
    store.push({ tone, title })
    expect(store.items.map((n) => n.title)).toEqual(after)
    store.destroy()
  })

  test('a notice that replaces one on screen (key or text) takes no other away', () => {
    const store = new NoticeStore()
    for (const title of ['1', '2', '3']) store.push({ tone: 'error', title })
    store.push({ tone: 'warn', title: 'Wait', key: 'wait' })
    store.push({ tone: 'warn', title: 'Wait again', key: 'wait' })
    store.push({ tone: 'error', title: '2' })
    expect(store.items.map((n) => n.title)).toEqual(['1', '3', 'Wait again', '2'])
  })
})
