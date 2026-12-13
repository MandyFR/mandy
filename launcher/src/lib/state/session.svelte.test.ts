import { flushSync } from 'svelte'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { SessionClock } from './session.svelte'

beforeEach(() => {
  vi.useFakeTimers()
  vi.setSystemTime(1_000_000)
})
afterEach(() => vi.useRealTimers())

/** `seen`: the window is visible, not minimised and focused (the motion budget's `seen`). */
function setup() {
  const flag = $state({ playing: false, seen: true })
  const clock = new SessionClock(
    () => flag.playing,
    () => flag.seen,
  )
  return { flag, clock }
}

test('no session while the game is not playing', () => {
  const { clock } = setup()
  expect(clock.secs).toBeNull()
  clock.destroy()
})

test('it starts at 0 when playing begins and counts whole seconds', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  expect(clock.secs).toBe(0)
  vi.advanceTimersByTime(3000)
  expect(clock.secs).toBe(3)
  vi.advanceTimersByTime(754_000 - 3000)
  expect(clock.secs).toBe(754)
  clock.destroy()
})

test('it goes back to null when playing ends and the timer is cleared', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  vi.advanceTimersByTime(2000)
  flag.playing = false
  flushSync()
  expect(clock.secs).toBeNull()
  expect(vi.getTimerCount()).toBe(0)
  clock.destroy()
})

test('a second session starts from 0 again', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  vi.advanceTimersByTime(5000)
  flag.playing = false
  flushSync()
  vi.advanceTimersByTime(60_000)
  flag.playing = true
  flushSync()
  expect(clock.secs).toBe(0)
  clock.destroy()
})

test('destroy stops the timer', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  clock.destroy()
  expect(vi.getTimerCount()).toBe(0)
})

/** A mounted reader of the session time: what it saw, and its unmount. */
function mountReader(clock: SessionClock) {
  const seen: (number | null)[] = []
  const unmount = $effect.root(() => {
    $effect(() => {
      seen.push(clock.secs)
    })
  })
  flushSync()
  return { seen, unmount }
}

test('no timer runs while nothing reads the time, and a read is still right', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  expect(vi.getTimerCount()).toBe(0)
  vi.advanceTimersByTime(3000)
  expect(clock.secs).toBe(3)
  clock.destroy()
})

test('a mounted reader gets a new value each second; once it is gone the timer stops', async () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  const reader = mountReader(clock)
  vi.advanceTimersByTime(1000)
  flushSync()
  vi.advanceTimersByTime(1000)
  flushSync()
  expect(reader.seen).toEqual([0, 1, 2])
  reader.unmount()
  await Promise.resolve()
  expect(vi.getTimerCount()).toBe(0)
  clock.destroy()
})

test('while the window is not seen no timer runs and the reader has no time; seen again, it is right at once', async () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  const reader = mountReader(clock)
  expect(vi.getTimerCount()).toBe(1)
  flag.seen = false
  flushSync()
  await Promise.resolve()
  expect(vi.getTimerCount()).toBe(0)
  vi.advanceTimersByTime(10_000)
  flushSync()
  expect(reader.seen).toEqual([0, null])
  flag.seen = true
  flushSync()
  expect(reader.seen).toEqual([0, null, 10])
  expect(vi.getTimerCount()).toBe(1)
  vi.advanceTimersByTime(1000)
  flushSync()
  expect(reader.seen).toEqual([0, null, 10, 11])
  reader.unmount()
  clock.destroy()
})

test('playing while not seen: reading the time, in a reader or not, makes no timer and gives no time', () => {
  const { flag, clock } = setup()
  flag.seen = false
  flag.playing = true
  flushSync()
  expect(clock.secs).toBeNull()
  const reader = mountReader(clock)
  expect(reader.seen).toEqual([null])
  expect(vi.getTimerCount()).toBe(0)
  vi.advanceTimersByTime(5000)
  flushSync()
  expect(reader.seen).toEqual([null])
  expect(vi.getTimerCount()).toBe(0)
  reader.unmount()
  clock.destroy()
})

test('seen while playing starts the tick, the reader right at once; the start time was kept meanwhile', () => {
  const { flag, clock } = setup()
  flag.seen = false
  flag.playing = true
  flushSync()
  const reader = mountReader(clock)
  vi.advanceTimersByTime(42_000)
  flag.seen = true
  flushSync()
  expect(reader.seen).toEqual([null, 42])
  expect(vi.getTimerCount()).toBe(1)
  reader.unmount()
  clock.destroy()
})

test('peek gives the time without a timer, seen or not, in a reader or not; null when not playing', () => {
  const { flag, clock } = setup()
  expect(clock.peek()).toBeNull()
  flag.seen = false
  flag.playing = true
  flushSync()
  vi.advanceTimersByTime(63_000)
  const peeked: (number | null)[] = []
  const unmount = $effect.root(() => {
    $effect(() => void peeked.push(clock.peek()))
  })
  flushSync()
  expect(peeked).toEqual([63])
  flag.seen = true
  flushSync()
  expect(clock.peek()).toBe(63)
  expect(vi.getTimerCount()).toBe(0)
  unmount()
  clock.destroy()
})

test('the clock follows no page event of its own: the page hidden while seen says it is seen, the tick goes on', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  const reader = mountReader(clock)
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
  try {
    document.dispatchEvent(new Event('visibilitychange'))
    vi.advanceTimersByTime(1000)
    flushSync()
    vi.advanceTimersByTime(1000)
    flushSync()
    expect(reader.seen).toEqual([0, 1, 2])
  } finally {
    Reflect.deleteProperty(document, 'visibilityState')
  }
  reader.unmount()
  clock.destroy()
})

test('a reader mounted while the game is not playing keeps no timer', () => {
  const { clock } = setup()
  const reader = mountReader(clock)
  expect(reader.seen).toEqual([null])
  expect(vi.getTimerCount()).toBe(0)
  reader.unmount()
  clock.destroy()
})

test('destroy stops the tick of a reader still mounted', () => {
  const { flag, clock } = setup()
  flag.playing = true
  flushSync()
  const reader = mountReader(clock)
  expect(vi.getTimerCount()).toBe(1)
  clock.destroy()
  expect(vi.getTimerCount()).toBe(0)
  reader.unmount()
})
