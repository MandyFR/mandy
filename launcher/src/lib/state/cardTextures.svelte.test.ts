import { describe, expect, test, vi } from 'vitest'
import type { Package } from '../backend/types'
import { CardTexturesStore, type CardTexturesDeps } from './cardTextures.svelte'

const config = (cardTextures: string) => ({ launch: { cardTextures, cardTexturesDir: '' }, paths: { leonidaExe: 'x' } })

function made(choice: string, status: string, busy = false) {
  const install = vi.fn(async () => {})
  const runtimes = { checked: true, busy, packages: [{ id: 'dstorage', status } as Package], refresh: vi.fn(async () => {}), install }
  const settings = { config: config(choice), flush: vi.fn(async () => {}), setLaunch: vi.fn() }
  const commands = { cardTextures: vi.fn(), clearCardTextures: vi.fn() }
  return { install, store: new CardTexturesStore({ commands, settings, runtimes } as unknown as CardTexturesDeps) }
}

describe('the files the textures for the card need', () => {
  test('come by themselves once, and only when they are wanted and not there', async () => {
    for (const [choice, status, busy, calls] of [
      ['16', 'Missing', false, 1],
      ['all', 'Mismatch', false, 1],
      ['16', 'Verified', false, 0],
      ['no', 'Missing', false, 0],
      ['16', 'Missing', true, 0],
    ] as const) {
      const { install, store } = made(choice, status, busy)
      await store.fetch()
      expect(install, `${choice} ${status} ${busy}`).toHaveBeenCalledTimes(calls)
      if (calls) expect(install).toHaveBeenCalledWith('dstorage')
    }
  })
})
