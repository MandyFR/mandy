import { describe, expect, test, vi } from 'vitest'
import { EVENT_NAMES, createEvents, type ListenFn } from './events'

function fakeListen(): { listen: ListenFn; names: string[]; handlers: ((p: never) => void)[]; unlisten: () => void } {
  const names: string[] = []
  const handlers: ((p: never) => void)[] = []
  const unlisten = vi.fn()
  const listen: ListenFn = <T>(event: string, handler: (payload: T) => void) => {
    names.push(event)
    handlers.push(handler as (p: never) => void)
    return Promise.resolve(unlisten)
  }
  return { listen, names, handlers, unlisten }
}

const table = [
  ['onProcessStatus', 'process-status'],
  ['onProcessLog', 'process-log'],
  ['onGameFilesProgress', 'gamefiles-progress'],
  ['onRuntimeProgress', 'runtime-progress'],
  ['onModProgress', 'mod-progress'],
  ['onUpdateProgress', 'update-progress'],
  ['onLauncherStats', 'launcher-stats'],
  ['onPlaytimeChanged', 'playtime-changed'],
  ['onSelfInstallProgress', 'selfinstall-progress'],
  ['onPcFixProgress', 'pcfix-progress'],
  ['onTexturesAhead', 'textures-progress'],
] as const

describe('events', () => {
  test('the eleven names', () => {
    expect([...EVENT_NAMES].sort()).toEqual(table.map((r) => r[1]).sort())
  })

  test.each(table)('%s listens to %s, passes the payload through and returns the unlisten', async (method, name) => {
    const fake = fakeListen()
    const received: unknown[] = []
    const subscribe = createEvents(fake.listen)[method] as (h: (p: unknown) => void) => Promise<() => void>
    const off = await subscribe((p) => received.push(p))
    expect(fake.names).toEqual([name])
    const payload = { sample: 1 }
    fake.handlers[0]!(payload as never)
    expect(received).toEqual([payload])
    expect(received[0]).toBe(payload)
    expect(off).toBe(fake.unlisten)
  })
})
