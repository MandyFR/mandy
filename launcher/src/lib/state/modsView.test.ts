import { describe, expect, test } from 'vitest'
import type { ModStatus } from '../backend/types'
import { KIND_ORDER, describe as describeMod, groupMods, modRow, modsSummary, progressShare } from './modsView'

function mod(over: Partial<ModStatus> = {}): ModStatus {
  return {
    id: 'a',
    name: 'A',
    author: 'someone',
    kind: 'menu',
    version: 'v1',
    repo: 'https://github.com/someone/a',
    description: {
      en: 'English',
      fr: 'Français',
      de: 'Deutsch',
      es: 'Español',
      pt: 'Português',
      ru: 'Русский',
    },
    needs: [],
    missingNeeds: [],
    size: 10,
    pending: false,
    state: 'notInstalled',
    installedVersion: null,
    changed: [],
    ...over,
  }
}

describe('groupMods', () => {
  test('kinds in the page order, each by name, empty kinds left out', () => {
    const groups = groupMods([
      mod({ id: 'mp', name: 'Coop', kind: 'multiplayer' }),
      mod({ id: 'z', name: 'Zed', kind: 'menu' }),
      mod({ id: 'cam', name: 'Cam', kind: 'camera' }),
      mod({ id: 'b', name: 'Bee', kind: 'menu' }),
    ])
    expect(groups.map((g) => g.kind)).toEqual(['menu', 'camera', 'multiplayer'])
    expect(groups[0]!.mods.map((m) => m.id)).toEqual(['b', 'z'])
  })

  test('every kind of the backend has a place', () => {
    expect([...KIND_ORDER].sort()).toEqual(['camera', 'menu', 'multiplayer', 'picture', 'scripts', 'world'])
  })
})

describe('modRow', () => {
  test('a mod not installed offers Install; a pending one says coming soon and offers nothing', () => {
    expect(modRow(mod())).toMatchObject({ primary: 'install', removable: false, soon: false })
    expect(modRow(mod({ pending: true }))).toMatchObject({ primary: null, removable: false, soon: true })
  })

  test('an installed mod offers Remove only', () => {
    expect(modRow(mod({ state: 'installed' }))).toMatchObject({
      primary: null,
      removable: true,
      soon: false,
      tone: 'ok',
    })
  })

  test('an update or a repair needs a checked hash too; Remove stays', () => {
    expect(modRow(mod({ state: 'update' }))).toMatchObject({ primary: 'update', removable: true, tone: 'warn' })
    expect(modRow(mod({ state: 'changed' }))).toMatchObject({ primary: 'repair', removable: true })
    expect(modRow(mod({ state: 'update', pending: true }))).toMatchObject({
      primary: null,
      removable: true,
      soon: true,
    })
    expect(modRow(mod({ state: 'installed', pending: true }))).toMatchObject({ primary: null, soon: false })
    // One no longer offered can only be removed.
    for (const state of ['installed', 'update', 'changed'] as const) {
      expect(modRow(mod({ state, withdrawn: true }))).toMatchObject({ primary: null, removable: true, tone: 'warn' })
    }
  })

  test('files put there by hand are neither installed over nor removed by the launcher', () => {
    expect(modRow(mod({ state: 'byHand' }))).toMatchObject({
      primary: null,
      removable: false,
      state: 'mods.state.by_hand',
    })
  })
})

test('the description in the window language, English when that one is empty', () => {
  const m = mod()
  expect(describeMod(m.description, 'fr')).toBe('Français')
  expect(describeMod({ ...m.description, de: ' ' }, 'de')).toBe('English')
})

test('progressShare follows only the mod it is about, and needs a total', () => {
  expect(progressShare({ id: 'a', bytes: 5, total: 10 }, 'a')).toBe(0.5)
  expect(progressShare({ id: 'b', bytes: 5, total: 10 }, 'a')).toBeNull()
  expect(progressShare({ id: 'a', bytes: 5, total: null }, 'a')).toBeNull()
  expect(progressShare(null, 'a')).toBeNull()
})

test('modsSummary counts the launcher installs, the ready and the coming soon', () => {
  const summary = modsSummary([
    mod({ state: 'installed' }),
    mod({ state: 'update' }),
    mod({ state: 'notInstalled' }),
    mod({ state: 'notInstalled', pending: true }),
    mod({ state: 'byHand' }),
  ])
  expect(summary).toEqual({ installed: 2, available: 1, soon: 1 })
})
