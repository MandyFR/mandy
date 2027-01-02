import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import type { ModStatus, OwnKeyUse } from '../backend/types'
import en from '../i18n/locales/en.json'
import {
  KIND_LABEL,
  KIND_ORDER,
  chainShare,
  clashLines,
  comesWith,
  dependantsOf,
  describe as describeMod,
  found,
  keyText,
  kindsOf,
  lackOf,
  modRow,
  modsSummary,
  shelve,
  unknownBase,
} from './modsView'

function mod(over: Partial<ModStatus> = {}): ModStatus {
  return {
    id: 'a',
    name: 'A',
    author: 'someone',
    kind: 'menu',
    version: 'v1',
    repo: 'https://github.com/someone/a',
    licence: 'MIT',
    pitch: { en: 'English', fr: 'Français', de: 'Deutsch', es: 'Español', pt: 'Português', ru: 'Русский' },
    description: {
      en: 'English',
      fr: 'Français',
      de: 'Deutsch',
      es: 'Español',
      pt: 'Português',
      ru: 'Русский',
    },
    key: null,
    clashes: [],
    latest: null,
    tried: null,
    waits: null,
    needs: [],
    needsMods: [],
    missingNeeds: [],
    missingMods: [],
    size: 10,
    pending: false,
    state: 'notInstalled',
    installedVersion: null,
    changed: [],
    files: [],
    off: false,
    parts: [],
    ...over,
  }
}

describe('shelve', () => {
  test('what is there, what we tried, what we did not, what cannot be had yet; each by kind and name', () => {
    const shelves = shelve(
      [
        mod({ id: 'z', name: 'Zed', kind: 'menu' }),
        mod({ id: 'cam', name: 'Cam', kind: 'camera', tried: '2.2.0' }),
        mod({ id: 'menu', name: 'Menu', kind: 'menu', tried: '2.2.0' }),
        mod({ id: 'b', name: 'Bee', kind: 'menu' }),
        mod({ id: 'drive', name: 'Drive', kind: 'driving' }),
        mod({ id: 'later', name: 'Later', kind: 'menu', pending: true, waits: 'trial' }),
        mod({ id: 'mine', name: 'Mine', kind: 'sound', state: 'byHand' }),
      ],
      null,
    )
    expect(shelves.ready.map((m) => m.id)).toEqual(['menu', 'cam'])
    expect(shelves.untried.map((m) => m.id)).toEqual(['b', 'z', 'drive'])
    expect(shelves.waiting.map((m) => m.id)).toEqual(['later'])
    expect(shelves.here.map((m) => m.id)).toEqual(['mine'])
  })

  test('a pending mod that is there stays with what is there: the player looks for it to remove it', () => {
    const shelves = shelve([mod({ state: 'installed', pending: true })], null)
    expect(shelves.here).toHaveLength(1)
    expect(shelves.waiting).toHaveLength(0)
  })

  test('a kind shows its own mods only, and only the kinds with a mod are offered, in the page order', () => {
    const all = [mod({ id: 'a', kind: 'sound' }), mod({ id: 'b', kind: 'driving' })]
    expect(shelve(all, 'sound').untried.map((m) => m.id)).toEqual(['a'])
    expect(kindsOf(all)).toEqual(['driving', 'sound'])
  })

  test('every kind of the backend has a place and a name', () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'mods.rs'), 'utf8')
    const kinds = /pub enum Kind \{([^}]*)\}/
      .exec(rust)![1]!
      .match(/\w+/g)!
      .map((kind) => kind.toLowerCase())
    expect([...KIND_ORDER].sort()).toEqual(kinds.sort())
    for (const kind of KIND_ORDER) expect(en).toHaveProperty([KIND_LABEL[kind]])
  })
})

test('the search takes every word, in any order, without capitals or accents, in the names and in the files', () => {
  const texts = ['Café radio', 'Zoé', 'plugins/RadioVice.asi']
  for (const query of ['radio', 'RADIO cafe', 'zoe', 'vice.asi', ' plugins/ ', '']) {
    expect(found(query, texts), query).toBe(true)
  }
  for (const query of ['radio boat', 'x']) expect(found(query, texts), query).toBe(false)
})

describe('comesWith', () => {
  const hook = mod({ id: 'hook' })
  const plugin = mod({ id: 'plugin', missingNeeds: ['Hook.dll'], missingMods: ['hook'] })

  test('the mod that brings what is missing, when the launcher can install it', () => {
    expect(comesWith(plugin, [hook, plugin]).map((m) => m.id)).toEqual(['hook'])
    expect(comesWith(hook, [hook, plugin])).toEqual([])
  })

  test('one that is there but off is turned on, whoever put it there', () => {
    const off = mod({ ...hook, state: 'byHand', off: true })
    expect(comesWith(plugin, [off, plugin]).map((m) => m.id)).toEqual(['hook'])
  })

  test('none when that one cannot be installed from here: still pending, put there by hand, or not in the list', () => {
    for (const other of [mod({ ...hook, pending: true }), mod({ ...hook, state: 'byHand' })]) {
      expect(comesWith(plugin, [other, plugin])).toEqual([])
    }
    expect(comesWith(plugin, [plugin])).toEqual([])
  })
})

describe('a mod that runs on another', () => {
  const needs = { needs: ['Hook.dll'], needsMods: ['hook'] }
  const lacks = { ...needs, missingNeeds: ['Hook.dll'], missingMods: ['hook'] }
  const hook = (over: Partial<ModStatus> = {}) => mod({ id: 'hook', name: 'Hook', ...over })
  const plugin = (over: Partial<ModStatus> = {}) => mod({ id: 'plugin', state: 'installed', ...lacks, ...over })

  test('it does nothing without it: missing, or off', () => {
    expect(lackOf(plugin(), [hook()])).toMatchObject({ how: 'missing', names: 'Hook' })
    expect(lackOf(plugin(), [hook({ state: 'installed', off: true })])).toMatchObject({ how: 'off', names: 'Hook' })
  })

  test('nothing is said of one that is off, not there, or has all it needs', () => {
    expect(lackOf(plugin({ off: true }), [hook()])).toBeNull()
    expect(lackOf(plugin({ state: 'notInstalled' }), [hook()])).toBeNull()
    expect(lackOf(plugin({ missingNeeds: [], missingMods: [] }), [hook({ state: 'installed' })])).toBeNull()
  })

  test('the file is named when no mod brings it, or when the player put that mod there without it', () => {
    expect(lackOf(plugin({ missingMods: [] }), [])).toMatchObject({ how: 'missing', names: 'Hook.dll' })
    expect(lackOf(plugin(), [hook({ state: 'byHand' })])).toMatchObject({ how: 'missing', names: 'Hook.dll' })
  })

  test('those that stop with it are the ones there that need it', () => {
    const all = [
      hook(),
      plugin(),
      plugin({ id: 'away', state: 'notInstalled' }),
      mod({ id: 'alone', state: 'installed' }),
    ]
    expect(dependantsOf(hook(), all).map((m) => m.id)).toEqual(['plugin'])
  })

  test('one put there by hand has a version nobody knows', () => {
    const there = plugin({ ...needs, missingNeeds: [], missingMods: [] })
    expect(unknownBase(there, [hook({ state: 'byHand' })])?.id).toBe('hook')
    expect(unknownBase(there, [hook({ state: 'installed' })])).toBeNull()
  })
})

describe('the keys of a mod', () => {
  test('those Mandy reads too are said once for each thing they do, then those of another mod', () => {
    const one = mod({
      clashes: [
        { key: 'T', ours: 'game', with: null },
        { key: 'F6', ours: 'mouse', with: null },
        { key: 'G', ours: 'game', with: null },
        { key: 'F11', ours: null, with: 'garage' },
      ],
    })
    expect(clashLines(one, [mod({ id: 'garage', name: 'Garage' })])).toEqual([
      { id: 'mods.clash.game', keys: ['T', 'G'], name: '' },
      { id: 'mods.clash.mouse', keys: ['F6'], name: '' },
      { id: 'mods.clash.mod', keys: ['F11'], name: 'Garage' },
    ])
  })

  test('every use of a key the backend knows has its sentence', () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'mods.rs'), 'utf8')
    const uses = /pub enum Use \{([^}]*)\}/
      .exec(rust)![1]!
      .replace(/\/\/\/.*/g, '')
      .match(/\w+/g)!
      .map((use) => use[0]!.toLowerCase() + use.slice(1))
    expect(uses.length).toBeGreaterThan(5)
    for (const use of uses) {
      const [line] = clashLines(mod({ clashes: [{ key: 'A', ours: use as OwnKeyUse, with: null }] }), [])
      expect(en, use).toHaveProperty([line!.id])
    }
  })

  test('they are written as on the player’s keyboard', () => {
    const say = (id: string) => ({ 'mods.key.shift': 'Maj', 'mods.key.ctrl': 'Ctrl', 'mods.key.end': 'Fin' })[id] ?? id
    expect(keyText('Ctrl + Shift + M', say)).toBe('Ctrl + Maj + M')
    expect(keyText('F12, End', say)).toBe('F12, Fin')
  })
})

describe('modRow', () => {
  test('a mod not installed offers Install; a pending one offers nothing', () => {
    expect(modRow(mod())).toMatchObject({ primary: 'install', removable: false, waiting: false })
    expect(modRow(mod({ pending: true }))).toMatchObject({ primary: null, removable: false, waiting: true })
  })

  test('an installed mod offers Remove only', () => {
    expect(modRow(mod({ state: 'installed' }))).toMatchObject({
      primary: null,
      removable: true,
      waiting: false,
      tone: 'ok',
    })
  })

  test('an update or a repair needs a checked hash too; Remove stays', () => {
    expect(modRow(mod({ state: 'update' }))).toMatchObject({ primary: 'update', removable: true, tone: 'warn' })
    expect(modRow(mod({ state: 'changed' }))).toMatchObject({ primary: 'repair', removable: true })
    expect(modRow(mod({ state: 'update', pending: true }))).toMatchObject({
      primary: null,
      removable: true,
      waiting: true,
    })
    expect(modRow(mod({ state: 'installed', pending: true }))).toMatchObject({ primary: null, waiting: false })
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

test('chainShare counts every download of the install, by its size, and needs a total', () => {
  const chain = [mod({ id: 'hook', size: 30 }), mod({ id: 'a', size: 10 })]
  expect(chainShare({ id: 'hook', bytes: 15, total: 30 }, chain)).toBe(0.375)
  expect(chainShare({ id: 'a', bytes: 5, total: 10 }, chain)).toBe(0.875)
  expect(chainShare({ id: 'a', bytes: 5, total: 10 }, [chain[1]!])).toBe(0.5)
  expect(chainShare({ id: 'b', bytes: 5, total: 10 }, chain)).toBeNull()
  expect(chainShare({ id: 'a', bytes: 5, total: null }, chain)).toBeNull()
  expect(chainShare(null, chain)).toBeNull()
})

test('modsSummary counts what is there, whoever put it there, what can be installed and what cannot yet', () => {
  const summary = modsSummary([
    mod({ state: 'installed' }),
    mod({ state: 'update' }),
    mod({ state: 'notInstalled' }),
    mod({ state: 'notInstalled', tried: '2.2.0' }),
    mod({ state: 'notInstalled', pending: true }),
    mod({ state: 'byHand' }),
  ])
  expect(summary).toEqual({ installed: 3, available: 2, waiting: 1 })
})
