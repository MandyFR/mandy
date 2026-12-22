import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { TeamMessage } from '../backend/types'
import { MESSAGE_EVERY_MS, MESSAGE_FIRST_MS, MessageStore } from './message.svelte'

const message = (id: string): TeamMessage => ({ id, title: { en: id }, text: { en: id }, button: null, date: null })

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

function setup(answer: () => Promise<TeamMessage | null>, seen?: string[]) {
  const config = $state({ messagesSeen: seen })
  const teamMessage = vi.fn(answer)
  let active = false
  const store = new MessageStore({
    commands: { teamMessage },
    settings: {
      config: config as never,
      markMessageSeen: (id: string) => void (config.messagesSeen = [...(config.messagesSeen ?? []), id]),
    },
    processActive: () => active,
  })
  return { store, teamMessage, config, run: (on: boolean) => (active = on) }
}

test('looked for at the start, then every six hours, not while a game runs, and no more once closed down', async () => {
  const { store, teamMessage, run } = setup(() => Promise.resolve(null))
  await store.start()
  expect(teamMessage).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(MESSAGE_EVERY_MS)
  expect(teamMessage).toHaveBeenCalledTimes(2)
  run(true)
  await vi.advanceTimersByTimeAsync(MESSAGE_EVERY_MS)
  expect(teamMessage).toHaveBeenCalledTimes(2)
  run(false)
  // The install box was up at the start: started again, there is still one timer.
  await store.start()
  await vi.advanceTimersByTimeAsync(MESSAGE_EVERY_MS)
  expect(teamMessage).toHaveBeenCalledTimes(4)
  store.destroy()
  await vi.advanceTimersByTimeAsync(3 * MESSAGE_EVERY_MS)
  expect(teamMessage).toHaveBeenCalledTimes(4)
})

test('a message closed is gone for good; a new one, found later, shows', async () => {
  let said = message('a')
  const { store, config } = setup(() => Promise.resolve(said))
  await store.start()
  expect(store.current?.id).toBe('a')
  store.close()
  expect(store.current).toBeNull()
  expect(config.messagesSeen).toEqual(['a'])
  said = message('b')
  await vi.advanceTimersByTimeAsync(MESSAGE_EVERY_MS)
  expect(store.current?.id).toBe('b')
  store.destroy()
})

test('settled once answered, refused, or after three seconds', async () => {
  const answered = setup(() => Promise.resolve(null)).store
  expect(answered.settled).toBe(false)
  await answered.start()
  expect(answered.settled).toBe(true)
  const refused = setup(() => Promise.reject(new Error('offline'))).store
  await refused.start()
  expect(refused.settled).toBe(true)
  expect(refused.current).toBeNull()
  const silent = setup(() => new Promise(() => {})).store
  void silent.start()
  await vi.advanceTimersByTimeAsync(MESSAGE_FIRST_MS - 1)
  expect(silent.settled).toBe(false)
  await vi.advanceTimersByTimeAsync(1)
  expect(silent.settled).toBe(true)
  for (const store of [answered, refused, silent]) store.destroy()
})
