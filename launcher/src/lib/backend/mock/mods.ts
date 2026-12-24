import catalogue from '../../../../src-tauri/catalogue/mods.json'
import type { ModClash, ModKind, ModStatus, ModTexts, ModWaits, ModsReport, OwnKeyUse } from '../types'

const text = (en: string): ModTexts => ({ en, fr: en, de: en, es: en, pt: en, ru: en })

const base: Omit<ModStatus, 'id' | 'name' | 'kind' | 'pitch' | 'description'> = {
  author: 'sample-author',
  version: 'v1.0.0',
  // Not an address: the front end loads nothing from the network, and the backend opens a mod's page by its id.
  repo: 'sample-author/sample-mod',
  licence: 'MIT',
  key: null,
  clashes: [],
  latest: null,
  tried: null,
  waits: null,
  needs: [],
  needsMods: [],
  missingNeeds: [],
  missingMods: [],
  size: 1_048_576,
  pending: false,
  state: 'notInstalled',
  installedVersion: null,
  changed: [],
  files: [],
  off: false,
}

/** The mock's mods folder: a few sample mods in every state the page shows (none is a real mod). */
export function sampleMods(): ModsReport {
  return {
    folder: 'C:\\Example\\Mandy\\bin\\mods',
    mods: [
      {
        ...base,
        id: 'sample-hook',
        name: 'Sample hook',
        kind: 'menu',
        pitch: text('Loads the other samples'),
        description: text('A sample script hook with a menu (mock data).'),
        key: 'F4',
        tried: '2.2.0',
        state: 'installed',
        installedVersion: 'v1.0.0',
        files: ['SampleHook.dll'],
      },
      {
        ...base,
        id: 'sample-road',
        name: 'Sample road',
        kind: 'driving',
        pitch: text('A sample drive'),
        description: text('A sample driving mod we used in the game (mock data).'),
        key: 'F11',
        tried: '2.2.0',
      },
      {
        ...base,
        id: 'sample-menu',
        name: 'Sample menu',
        kind: 'menu',
        pitch: text('A sample trainer'),
        description: text('A sample trainer whose hash is not checked yet (mock data).'),
        pending: true,
        waits: 'trial',
      },
      {
        ...base,
        id: 'sample-camera',
        name: 'Sample camera',
        kind: 'camera',
        pitch: text('A sample view'),
        description: text('A sample camera mod ready to install (mock data).'),
        key: 'F7',
        clashes: [{ key: 'F7', ours: 'firstPerson', with: null }],
        latest: 'v1.2.0',
        size: 289_792,
      },
      {
        ...base,
        id: 'sample-plugin',
        name: 'Sample plugin',
        kind: 'comfort',
        pitch: text('A sample for the hook'),
        description: text('A sample plugin that needs the hook (mock data).'),
        needs: ['SampleBase.dll'],
        missingNeeds: ['SampleBase.dll'],
        state: 'update',
        installedVersion: 'v0.9.0',
        files: ['SamplePlugin.asi'],
        off: true,
      },
      {
        ...base,
        id: 'sample-coop',
        name: 'Sample co-op',
        kind: 'multiplayer',
        pitch: text('A sample game together'),
        description: text('A sample co-op mod put in the folder by hand (mock data).'),
        state: 'byHand',
        files: ['SampleCoop.dll'],
      },
    ],
    others: [{ name: 'MyOwnMod.asi', enabled: true, size: 184_320, conflict: false }],
    profiles: { active: 'Default', saved: ['Photos'], pending: false },
  }
}

/** What each mod lacks, once a mod it runs on came, left, or was turned on or off. */
export function settle(mods: ModStatus[]): ModStatus[] {
  return mods.map((mod) => {
    if (mod.needsMods.length === 0) return mod
    const missingMods = mod.needsMods.filter((id) =>
      mods.some((other) => other.id === id && (other.state === 'notInstalled' || other.off)),
    )
    return { ...mod, missingMods, missingNeeds: missingMods.length > 0 ? mod.needs : [] }
  })
}

/** Some of Mandy's keys (mods.rs `OURS`), for the shipped catalogue in the mock. */
const OURS: Partial<Record<string, OwnKeyUse>> = {
  F4: 'trainer',
  F6: 'mouse',
  F8: 'vehicleCamera',
  U: 'online',
  Y: 'online',
  Ctrl: 'game',
  G: 'game',
  H: 'game',
  M: 'game',
  R: 'game',
  T: 'game',
  Mouse4: 'game',
  Mouse5: 'game',
}

/** The catalogue the launcher ships, as the page shows it: with none of its mods there, or with two of them. */
export function catalogueMods(which: 'catalogue' | 'installed'): ModsReport {
  const there: Record<string, Partial<ModStatus>> = which === 'catalogue'
    ? {}
    : {
        vicehook: { state: 'installed', installedVersion: 'v0.31.0', files: ['ViceHook.dll'] },
        x3gps: { state: 'update', installedVersion: 'v0.3.1', files: ['x3GPS.dll'] },
      }
  const clashesOf = (keys: string[] | undefined): ModClash[] =>
    (keys ?? []).flatMap((key) => (OURS[key] ? [{ key, ours: OURS[key], with: null }] : []))
  return {
    ...sampleMods(),
    others: [],
    profiles: { active: 'Default', saved: [], pending: false },
    mods: settle(
      catalogue.mods
        .filter((m) => !('withdrawn' in m))
        .map((m) => ({
          ...base,
          id: m.id,
          name: m.name,
          author: m.author,
          kind: m.kind as ModKind,
          version: m.version,
          repo: m.repo.replace(/^https:\/\/[^/]+\//, ''),
          licence: m.licence,
          pitch: m.pitch,
          description: m.description,
          key: m.key ?? null,
          clashes: clashesOf(m.keys),
          latest: m.latest ?? null,
          tried: m.tried ?? null,
          waits: (m.waits as ModWaits | undefined) ?? null,
          needs: m.needs,
          // Every one of them is brought by ViceHook.
          needsMods: m.needs.length > 0 ? ['vicehook'] : [],
          size: m.assets.reduce((sum, asset) => sum + asset.size, 0),
          pending: m.assets.some((asset) => asset.sha256.length !== 64),
          ...there[m.id],
        })),
    ),
  }
}
