import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { PLAYERS_EVERY_MS, PlayersStore } from './players.svelte'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

function players(answers: (number | null | Error)[], wanted = () => true) {
  const playersNow = vi.fn(() => {
    const answer = answers.shift() ?? null
    return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer)
  })
  return { store: new PlayersStore({ commands: { playersNow }, wanted }), playersNow }
}

test('it is asked for every five minutes while it is on screen, and never in between', async () => {
  const { store, playersNow } = players([31, 32, 33])
  expect(store.playing).toBeNull()
  let leave = store.watch()
  await vi.advanceTimersByTimeAsync(0)
  expect(store.playing).toBe(31)
  // Other pages and back, several times.
  for (let i = 0; i < 5; i++) {
    leave()
    await vi.advanceTimersByTimeAsync(30_000)
    leave = store.watch()
  }
  expect(playersNow).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(PLAYERS_EVERY_MS - 5 * 30_000)
  expect(playersNow).toHaveBeenCalledTimes(2)
  expect(store.playing).toBe(32)
  // Off the screen, nothing is asked however long it lasts.
  leave()
  await vi.advanceTimersByTimeAsync(10 * PLAYERS_EVERY_MS)
  expect(playersNow).toHaveBeenCalledTimes(2)
  leave = store.watch()
  await vi.advanceTimersByTimeAsync(0)
  expect(store.playing).toBe(33)
  leave()
})

test('without an answer, and with nobody in game, there is nothing to show', async () => {
  const { store } = players([31, new Error('HTTP 500'), 0, null])
  const leave = store.watch()
  const shown: (number | null)[] = []
  for (let i = 0; i < 4; i++) {
    await vi.advanceTimersByTimeAsync(i === 0 ? 0 : PLAYERS_EVERY_MS)
    shown.push(store.playing)
  }
  expect(shown).toEqual([31, null, null, null])
  leave()
})

test('a player who does not count their games asks for nothing and sees nothing', async () => {
  let wanted = false
  const { store, playersNow } = players([31], () => wanted)
  store.watch()()
  expect(playersNow).not.toHaveBeenCalled()
  wanted = true
  const leave = store.watch()
  await vi.advanceTimersByTimeAsync(0)
  expect(store.playing).toBe(31)
  wanted = false
  expect(store.playing).toBeNull()
  leave()
})
