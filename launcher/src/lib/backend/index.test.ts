import { afterEach, describe, expect, test, vi } from 'vitest'
import { loadBackend } from './index'

afterEach(() => {
  vi.unstubAllEnvs()
  history.replaceState(null, '', '/')
})

describe('loadBackend', () => {
  test('throws outside Tauri when not in mock mode', async () => {
    await expect(loadBackend()).rejects.toThrow(/Tauri/)
  })

  test('mock mode picks the scenario from ?scenario=, defaulting to ready', async () => {
    vi.stubEnv('MODE', 'mock')
    const dflt = await loadBackend()
    await expect(dflt.commands.prepareStatus({} as never)).resolves.toEqual({ state: 'prepared' })
    history.replaceState(null, '', '/?scenario=first-start')
    const first = await loadBackend()
    await expect(first.commands.prepareStatus({} as never)).resolves.toEqual({ state: 'not_prepared' })
  })

  test('an unknown scenario name falls back to ready', async () => {
    vi.stubEnv('MODE', 'mock')
    history.replaceState(null, '', '/?scenario=nope')
    const backend = await loadBackend()
    await expect(backend.commands.prepareStatus({} as never)).resolves.toEqual({ state: 'prepared' })
  })

  describe('?record=1', () => {
    async function statusLinesFor(search: string, listeners = 1): Promise<string[]> {
      vi.useFakeTimers()
      try {
        vi.stubEnv('MODE', 'mock')
        history.replaceState(null, '', `/${search}`)
        const info = vi.spyOn(console, 'info').mockImplementation(() => {})
        const backend = await loadBackend()
        const received: unknown[] = []
        for (let i = 0; i < listeners; i++) await backend.events.onProcessStatus((s) => received.push(s))
        await backend.commands.startProcess({} as never, 'play', false)
        await vi.advanceTimersByTimeAsync(60_000)
        expect(received.length).toBeGreaterThan(0) // the app's own handler is fed whatever is recorded
        return info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith('[record] '))
      } finally {
        vi.useRealTimers()
        vi.restoreAllMocks()
      }
    }

    test('logs the process statuses of a dev build', async () => {
      const lines = await statusLinesFor('?record=1')
      expect(lines.length).toBeGreaterThan(0)
      expect(JSON.parse(lines[0]!.slice('[record] '.length))).toMatchObject({ kind: 'play', t: expect.any(Number) })
    })

    test('logs each status once however many listeners the app has', async () => {
      const once = await statusLinesFor('?record=1', 1)
      const twice = await statusLinesFor('?record=1', 2)
      expect(twice).toHaveLength(once.length)
    })

    test('logs nothing without ?record=1', async () => {
      expect(await statusLinesFor('?scenario=ready')).toEqual([])
    })

    test('logs nothing when DEV is false', async () => {
      vi.stubEnv('DEV', false)
      expect(await statusLinesFor('?record=1')).toEqual([])
    })
  })
})
