import { describe, expect, test, vi } from 'vitest'
import { SETTINGS_LAYOUT, type LayoutRow } from '../settings/layout'
import { commitRow } from './settingsActions'
import type { Stores } from './stores'

const rows = Object.values(SETTINGS_LAYOUT).flatMap((sections) => sections.flatMap((section) => section.rows))
const row = (id: string): LayoutRow => rows.find((r) => r.id === id)!

const CARD = { gpu: 'NVIDIA GeForce RTX 3090', vramBytes: null, logicalCores: 8, os: 'Windows' }

function fakeStores() {
  const calls: [string, ...unknown[]][] = []
  const record =
    (name: string) =>
    (...args: unknown[]) => {
      calls.push([name, ...args])
    }
  const stores = {
    settings: {
      setLaunch: record('setLaunch'),
      setGraphicsPreset: record('setGraphicsPreset'),
      setMfgUnlocker: record('setMfgUnlocker'),
      setValue: record('setValue'),
      setLanguage: record('setLanguage'),
      setTheme: record('setTheme'),
    },
    hardware: { current: CARD },
    uiScale: { set: record('uiScale') },
    textures: { now: null },
  } as unknown as Stores
  return { stores, calls }
}

describe('commitRow sends a change to the store its source names', () => {
  test.each([
    ['skipIntro', true, ['setValue', 'menu_style.skip_intro', '1']],
    ['skipIntro', false, ['setValue', 'menu_style.skip_intro', 'default']],
    ['vsync', true, ['setValue', 'menu_style.vsync', '1']],
    ['vsync', false, ['setValue', 'menu_style.vsync', 'default']],
    // (On by itself: off is what the file says.)
    ['rayTracing', true, ['setValue', 'menu_style.ray_tracing', 'default']],
    ['rayTracing', false, ['setValue', 'menu_style.ray_tracing', '0']],
    ['console', 'ps5-pro', ['setGraphicsPreset', 'ps5-pro', CARD]],
    ['workers', '6', ['setLaunch', 'subrenderWorkers', 6]],
    ['dsCache', '40', ['setLaunch', 'dstorageCacheGb', 40]],
    ['dsCache', '0', ['setLaunch', 'dstorageCacheGb', 0]],
    ['dsCache', '', ['setLaunch', 'dstorageCacheGb', null]],
    ['texturesAhead', 'large', ['setLaunch', 'texturesAhead', 'large']],
    ['streamBudget', null, ['setLaunch', 'streamBudget', null]],
    ['streamBudget', 512, ['setLaunch', 'streamBudget', 512]],
    ['dlssPreset', 'K', ['setLaunch', 'dlssPreset', 'K']],
    ['texture_sharpness', 'full', ['setValue', 'texture_sharpness', 'full']],
    ['raw', 'LEONIDA_A=1', ['setLaunch', 'advanced', 'LEONIDA_A=1']],
    ['frame_rate', '30', ['setValue', 'frame_rate', '30']],
    ['gamma', 'default', ['setValue', 'gamma', 'default']],
    ['language', 'fr', ['setLanguage', 'fr']],
    ['language', '', ['setLanguage', '']],
    ['theme', 'ocean', ['setTheme', 'ocean']],
    ['uiSize', 'auto', ['uiScale', 'auto']],
    ['uiSize', '115', ['uiScale', 1.15]],
  ] as const)('%s <- %j', (id, value, expected) => {
    const { stores, calls } = fakeStores()
    commitRow(stores, row(id), value)
    expect(calls).toEqual([expected])
  })

  test('the MFG Unlocker switch goes to setMfgUnlocker with the card, which also picks or drops DLSS frame generation', () => {
    const { stores, calls } = fakeStores()
    commitRow(stores, row('useMfgUnlocker'), true)
    commitRow(stores, row('useMfgUnlocker'), false)
    expect(calls).toEqual([
      ['setMfgUnlocker', true, CARD],
      ['setMfgUnlocker', false, CARD],
    ])
  })

  test('a path or an action row is not a value: nothing is sent', () => {
    const { stores, calls } = fakeStores()
    commitRow(stores, row('gameDir'), 'D:/x')
    commitRow(stores, row('clearCache'), true)
    expect(calls).toEqual([])
  })

  test('uses the store it is given', () => {
    const { stores } = fakeStores()
    const spy = vi.spyOn(stores.settings, 'setValue')
    commitRow(stores, row('reflex'), 'boost')
    expect(spy).toHaveBeenCalledWith('reflex', 'boost')
  })
})
