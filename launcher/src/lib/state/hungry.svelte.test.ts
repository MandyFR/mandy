import { beforeEach, describe, expect, test, vi } from 'vitest'
import type { Hungry } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { HungryStore } from './hungry.svelte'

const who: Hungry = {
  free: 9,
  wants: 21,
  apps: [
    { pid: 1, name: 'Browser', bytes: 7 },
    { pid: 2, name: 'Mail', bytes: 2 },
  ],
}

function setup(quitApps: (pids: number[]) => Promise<string[]> = async () => []) {
  const [quit, play] = [vi.fn(quitApps), vi.fn()]
  const store = new HungryStore({ quitApps: quit })
  store.ask(who, play)
  return { store, quit, play }
}

beforeEach(() => i18n.setLang('en'))

describe('a Mac short of memory', () => {
  test('nothing is picked by itself, and nothing quits without that', async () => {
    const { store, quit, play } = setup()
    expect(store.picked).toEqual({ count: 0, bytes: 0 })
    await store.quit()
    expect(quit).not.toHaveBeenCalled()
    expect(play).not.toHaveBeenCalled()
  })

  test('those picked quit, and the game starts', async () => {
    const { store, quit, play } = setup()
    store.toggle(1)
    store.toggle(2)
    expect(store.picked).toEqual({ count: 2, bytes: 9 })
    store.toggle(2)
    expect(store.picked).toEqual({ count: 1, bytes: 7 })
    await store.quit()
    expect(quit).toHaveBeenCalledWith([1])
    expect(play).toHaveBeenCalledTimes(1)
    expect(store.state.kind).toBe('idle')
  })

  test('one that stays is named, and the game waits for a word', async () => {
    const { store, play } = setup(async () => ['Mail'])
    store.toggle(2)
    await store.quit()
    expect(store.state).toEqual({ kind: 'left', names: ['Mail'] })
    expect(play).not.toHaveBeenCalled()
    store.play()
    expect(play).toHaveBeenCalledTimes(1)
  })

  test('when nobody could be asked the game starts all the same', async () => {
    const { store, play } = setup(() => Promise.reject(new Error('no')))
    store.toggle(1)
    await store.quit()
    expect(play).toHaveBeenCalledTimes(1)
  })

  test('closing it starts nothing, and what was picked is forgotten', () => {
    const { store, play } = setup()
    store.toggle(1)
    store.close()
    expect(store.state.kind).toBe('idle')
    expect(play).not.toHaveBeenCalled()
    store.ask(who, play)
    expect(store.picked.count).toBe(0)
  })
})
