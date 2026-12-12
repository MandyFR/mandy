import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Events } from './events'
import { RECORD_PREFIX, parseRecordedStatuses, recordProcessStatuses, recordingRequested } from './record'
import type { ProcessStatus } from './types'

function status(patch: Partial<ProcessStatus> = {}): ProcessStatus {
  return {
    kind: 'play',
    active: true,
    message: 'Starting Play',
    done: null,
    total: null,
    failed: false,
    diagnostic: false,
    reason: null,
    playedSecs: null,
    ...patch,
  }
}

/** Events like the backend's: every `onProcessStatus` call is its own subscription that `fire` feeds. */
function fakeEvents(): {
  events: Events
  fire: (s: ProcessStatus) => void
  unlisten: () => void
  subscriptions: () => number
  active: () => number
} {
  const live = new Set<(s: ProcessStatus) => void>()
  let subscribed = 0
  const unlisten = vi.fn()
  const events = {
    onProcessStatus: (h: (s: ProcessStatus) => void) => {
      subscribed++
      live.add(h)
      return Promise.resolve(() => {
        unlisten()
        live.delete(h)
      })
    },
  } as unknown as Events
  return {
    events,
    fire: (s) => [...live].forEach((h) => h(s)),
    unlisten,
    subscriptions: () => subscribed,
    active: () => live.size,
  }
}

afterEach(() => {
  vi.unstubAllEnvs()
  vi.restoreAllMocks()
})

describe('recordingRequested', () => {
  test.each([
    ['?record=1', true],
    ['?scenario=ready&record=1', true],
    ['', false],
    ['?record=0', false],
    ['?record=', false],
    ['?record=true', false],
    ['?norecord=1', false],
  ])('%s gives %s in a dev build', (search, expected) => {
    expect(recordingRequested(search, true)).toBe(expected)
  })

  test('is false in a production build whatever the query says', () => {
    expect(recordingRequested('?record=1', false)).toBe(false)
  })
})

describe('recordProcessStatuses', () => {
  test('writes each status as one [record] JSON line with t in ms since the recording started', async () => {
    const info = vi.fn()
    const clock = [1000, 1250, 4000]
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, {
      dev: true,
      search: '?record=1',
      now: () => clock.shift()!,
      log: info,
    })
    const received: ProcessStatus[] = []
    await events.onProcessStatus((s) => received.push(s))
    const first = status()
    const second = status({ message: '@pipelines 40', done: 3, total: 9 })
    fake.fire(first)
    fake.fire(second)
    expect(received).toEqual([first, second]) // the handler still gets the payload untouched
    expect(received[0]).toBe(first)
    expect(info).toHaveBeenCalledTimes(2)
    const lines = info.mock.calls.map((c) => c[0] as string)
    expect(lines[0]!.startsWith(RECORD_PREFIX)).toBe(true)
    expect(lines.every((l) => !l.includes('\n'))).toBe(true)
    expect(JSON.parse(lines[0]!.slice(RECORD_PREFIX.length))).toEqual({ ...first, t: 250 })
    expect(JSON.parse(lines[1]!.slice(RECORD_PREFIX.length))).toEqual({ ...second, t: 3000 })
  })

  test('unsubscribing the only handler releases the real subscription', async () => {
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: vi.fn() })
    const off = await events.onProcessStatus(() => {})
    expect(fake.active()).toBe(1)
    off()
    await Promise.resolve()
    expect(fake.unlisten).toHaveBeenCalledTimes(1)
    expect(fake.active()).toBe(0)
  })

  test('two subscribers: one [record] line per status, both handlers get every status in order', async () => {
    const info = vi.fn()
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: info })
    const a: ProcessStatus[] = []
    const b: ProcessStatus[] = []
    await events.onProcessStatus((s) => a.push(s))
    await events.onProcessStatus((s) => b.push(s))
    expect(fake.subscriptions()).toBe(1) // one underlying subscription, however many listeners
    const sent = [status(), status({ message: 'Game running' }), status({ active: false, message: 'Play finished' })]
    sent.forEach((s) => fake.fire(s))
    expect(a).toEqual(sent)
    expect(b).toEqual(sent)
    expect(info).toHaveBeenCalledTimes(sent.length)
    expect(parseRecordedStatuses(info.mock.calls.map((c) => c[0] as string).join('\n'))).toEqual(sent)
  })

  test('unsubscribing one handler leaves the other working; the last one out releases the real subscription', async () => {
    const info = vi.fn()
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: info })
    const a: ProcessStatus[] = []
    const b: ProcessStatus[] = []
    const offA = await events.onProcessStatus((s) => a.push(s))
    const offB = await events.onProcessStatus((s) => b.push(s))
    fake.fire(status({ message: 'one' }))
    offA()
    offA() // a second call changes nothing
    fake.fire(status({ message: 'two' }))
    expect(a.map((s) => s.message)).toEqual(['one'])
    expect(b.map((s) => s.message)).toEqual(['one', 'two'])
    expect(info).toHaveBeenCalledTimes(2)
    expect(fake.unlisten).not.toHaveBeenCalled()
    offB()
    await Promise.resolve()
    expect(fake.unlisten).toHaveBeenCalledTimes(1)
    expect(fake.active()).toBe(0)
  })

  test('subscribing again after everyone left starts a fresh real subscription', async () => {
    const info = vi.fn()
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: info })
    const off = await events.onProcessStatus(() => {})
    off()
    await Promise.resolve()
    const got: ProcessStatus[] = []
    await events.onProcessStatus((s) => got.push(s))
    expect(fake.subscriptions()).toBe(2)
    fake.fire(status())
    expect(got).toHaveLength(1)
    expect(info).toHaveBeenCalledTimes(1)
  })

  test('a failing log never stops the handlers', async () => {
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, {
      dev: true,
      search: '?record=1',
      log: () => {
        throw new Error('console is gone')
      },
    })
    const got: ProcessStatus[] = []
    await events.onProcessStatus((s) => got.push(s))
    const sent = status()
    expect(() => fake.fire(sent)).not.toThrow()
    expect(got).toEqual([sent])
  })

  test('a handler that throws does not keep the next one from its status, and its error still surfaces', async () => {
    vi.useFakeTimers()
    try {
      const fake = fakeEvents()
      const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: vi.fn() })
      const boom = new Error('handler failed')
      await events.onProcessStatus(() => {
        throw boom
      })
      const got: ProcessStatus[] = []
      await events.onProcessStatus((s) => got.push(s))
      const sent = status()
      expect(() => fake.fire(sent)).not.toThrow()
      expect(got).toEqual([sent])
      expect(() => vi.runAllTimers()).toThrow(boom)
    } finally {
      vi.useRealTimers()
    }
  })

  test('keeps the other subscriptions of the events object', () => {
    const base = { onProcessLog: vi.fn(), onProcessStatus: vi.fn() } as unknown as Events
    const events = recordProcessStatuses(base, { dev: true, search: '?record=1', log: vi.fn() })
    expect(events.onProcessLog).toBe(base.onProcessLog)
  })

  test('records nothing without ?record=1', async () => {
    const info = vi.fn()
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?scenario=ready', log: info })
    expect(events).toBe(fake.events)
    await events.onProcessStatus(() => {})
    fake.fire(status())
    expect(info).not.toHaveBeenCalled()
  })

  test('records nothing in a production build, even with ?record=1 (DEV stubbed false)', async () => {
    vi.stubEnv('DEV', false)
    const info = vi.spyOn(console, 'info').mockImplementation(() => {})
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { search: '?record=1' })
    expect(events).toBe(fake.events)
    await events.onProcessStatus(() => {})
    fake.fire(status())
    expect(info).not.toHaveBeenCalled()
  })

  test('uses DEV and console.info by default (DEV stubbed true)', async () => {
    vi.stubEnv('DEV', true)
    const info = vi.spyOn(console, 'info').mockImplementation(() => {})
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { search: '?record=1' })
    await events.onProcessStatus(() => {})
    fake.fire(status())
    expect(info).toHaveBeenCalledTimes(1)
    expect(String(info.mock.calls[0]![0]).startsWith(RECORD_PREFIX)).toBe(true)
  })
})

describe('parseRecordedStatuses', () => {
  const line = (s: ProcessStatus, t: number): string => `${RECORD_PREFIX}${JSON.stringify({ ...s, t })}`

  test('turns pasted console lines back into the statuses, in order, without t', () => {
    const a = status()
    const b = status({ message: 'Game running' })
    const c = status({ active: false, message: 'Play finished', playedSecs: 95 })
    const pasted = [line(a, 0), line(b, 1500), line(c, 99000)].join('\n')
    expect(parseRecordedStatuses(pasted)).toEqual([a, b, c])
  })

  test('ignores lines without the prefix, blank lines, CRLF and devtools decoration before the prefix', () => {
    const a = status()
    const b = status({ message: 'Game running' })
    const pasted = [
      'some other console output',
      '',
      `index.ts:42 ${line(a, 0)}\r`,
      '[vite] connected.',
      `${line(b, 10)}   `,
      '[record]',
    ].join('\r\n')
    expect(parseRecordedStatuses(pasted)).toEqual([a, b])
  })

  test('skips a prefixed line whose JSON is broken or is not a status', () => {
    const a = status()
    const pasted = [
      `${RECORD_PREFIX}{not json`,
      `${RECORD_PREFIX}[1,2]`,
      `${RECORD_PREFIX}{"t":3}`,
      `${RECORD_PREFIX}null`,
      line(a, 5),
    ].join('\n')
    expect(parseRecordedStatuses(pasted)).toEqual([a])
  })

  test('is empty for text with no recorded line', () => {
    expect(parseRecordedStatuses('')).toEqual([])
    expect(parseRecordedStatuses('nothing here')).toEqual([])
  })

  test('round-trips what recordProcessStatuses writes', async () => {
    const out: string[] = []
    const fake = fakeEvents()
    const events = recordProcessStatuses(fake.events, { dev: true, search: '?record=1', log: (l) => out.push(l) })
    await events.onProcessStatus(() => {})
    const sent = [status(), status({ message: '@shaders 12', done: 1, total: 5, kind: 'shaders' })]
    sent.forEach((s) => fake.fire(s))
    expect(parseRecordedStatuses(out.join('\n'))).toEqual(sent)
  })
})
