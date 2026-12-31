import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { LOOKS_EVERY, MetalStore } from './metal.svelte'

const IMAGE = '/Users/me/Downloads/Game_Porting_Toolkit_4.0_beta_4.dmg'

function setup(fetch: () => Promise<void> = () => Promise.reject(new Error('[offline] Nobody answers'))) {
  const image = vi.fn(async (): Promise<string | null> => null)
  const take = vi.fn<(image: string) => Promise<void>>(async () => {})
  const [open, play] = [vi.fn(async () => {}), vi.fn()]
  const pick = vi.fn(async (): Promise<string | null> => null)
  const store = new MetalStore({ fetch, image, take, open, pick })
  const asked = store.ask(play)
  return { store, image, take, open, pick, play, asked }
}

/** Nobody has it for Mandy to fetch: the player is asked. */
async function ready() {
  const all = setup()
  await all.asked
  return all
}

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

describe("a Mac without Apple's D3DMetal", () => {
  test('it is fetched by itself, and the game starts', async () => {
    const { store, open, play, asked } = setup(async () => {})
    expect(store.state).toEqual({ kind: 'fetching' })
    store.close()
    expect(store.state).toEqual({ kind: 'fetching' })
    await asked
    expect(play).toHaveBeenCalledTimes(1)
    expect(store.state).toEqual({ kind: 'idle' })
    expect(open).not.toHaveBeenCalled()
  })

  test('where it cannot be fetched nothing is looked for or opened before the player says so', async () => {
    const { store, image, open } = await ready()
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY * 3)
    expect(store.state).toEqual({ kind: 'asked', why: null })
    expect(image).not.toHaveBeenCalled()
    expect(open).not.toHaveBeenCalled()
  })

  test("Apple's page opens, and the image is taken once the browser has it", async () => {
    const { store, image, take, open, play } = await ready()
    await store.get()
    expect(open).toHaveBeenCalledTimes(1)
    expect(store.state).toEqual({ kind: 'waiting' })
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY)
    expect(take).not.toHaveBeenCalled()
    image.mockResolvedValue(IMAGE)
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY)
    expect(take).toHaveBeenCalledWith(IMAGE)
    expect(play).toHaveBeenCalledTimes(1)
    expect(store.state).toEqual({ kind: 'idle' })
    const looked = image.mock.calls.length
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY * 3)
    expect(image).toHaveBeenCalledTimes(looked)
  })

  test('one that is there already is taken without the page', async () => {
    const { store, image, take, open, play } = await ready()
    image.mockResolvedValue(IMAGE)
    await store.get()
    expect(open).not.toHaveBeenCalled()
    expect(take).toHaveBeenCalledWith(IMAGE)
    expect(play).toHaveBeenCalledTimes(1)
  })

  test('the player names the file, or thinks better of it', async () => {
    const { store, take, pick, play } = await ready()
    await store.choose()
    expect(take).not.toHaveBeenCalled()
    expect(store.state).toEqual({ kind: 'asked', why: null })
    pick.mockResolvedValue('/Volumes/Disk/toolkit.dmg')
    await store.choose()
    expect(take).toHaveBeenCalledWith('/Volumes/Disk/toolkit.dmg')
    expect(play).toHaveBeenCalledTimes(1)
  })

  test('what was wrong with it is said, and the same one is not tried again by itself', async () => {
    const { store, image, take, open, play } = await ready()
    take.mockRejectedValueOnce(new Error('that is D3DMetal 3.0, not 4.0b4'))
    image.mockResolvedValue(IMAGE)
    await store.get()
    expect(store.state).toEqual({ kind: 'asked', why: 'that is D3DMetal 3.0, not 4.0b4' })
    expect(play).not.toHaveBeenCalled()
    await store.get()
    expect(open).toHaveBeenCalledTimes(1)
    expect(take).toHaveBeenCalledTimes(1)
    image.mockResolvedValue(IMAGE.replace('.dmg', ' (1).dmg'))
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY)
    expect(take).toHaveBeenCalledTimes(2)
    expect(play).toHaveBeenCalledTimes(1)
  })

  test('closing it ends the looking, and starts nothing', async () => {
    const { store, image, take, play } = await ready()
    await store.get()
    store.close()
    image.mockResolvedValue(IMAGE)
    await vi.advanceTimersByTimeAsync(LOOKS_EVERY * 3)
    expect(store.state).toEqual({ kind: 'idle' })
    expect(take).not.toHaveBeenCalled()
    expect(play).not.toHaveBeenCalled()
  })

  test('it is not closed while it is put in place', async () => {
    const { store, image, take, play } = await ready()
    let done = (): void => {}
    take.mockReturnValue(new Promise<void>((resolve) => (done = resolve)))
    image.mockResolvedValue(IMAGE)
    const got = store.get()
    await vi.advanceTimersByTimeAsync(0)
    store.close()
    expect(store.state).toEqual({ kind: 'putting' })
    done()
    await got
    expect(play).toHaveBeenCalledTimes(1)
  })
})
