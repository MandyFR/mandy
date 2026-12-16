import type { ModStatus, ModTexts, ModsReport } from '../types'

const text = (en: string): ModTexts => ({ en, fr: en, de: en, es: en, pt: en, ru: en })

const base: Omit<ModStatus, 'id' | 'name' | 'kind' | 'description'> = {
  author: 'sample-author',
  version: 'v1.0.0',
  // Not an address: the front end loads nothing from the network, and the backend opens a mod's page by its id.
  repo: 'sample-author/sample-mod',
  needs: [],
  missingNeeds: [],
  size: 1_048_576,
  pending: false,
  state: 'notInstalled',
  installedVersion: null,
  changed: [],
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
        description: text('A sample script hook with a menu (mock data).'),
        state: 'installed',
        installedVersion: 'v1.0.0',
      },
      {
        ...base,
        id: 'sample-menu',
        name: 'Sample menu',
        kind: 'menu',
        description: text('A sample trainer whose hash is not checked yet (mock data).'),
        pending: true,
      },
      {
        ...base,
        id: 'sample-camera',
        name: 'Sample camera',
        kind: 'camera',
        description: text('A sample camera mod ready to install (mock data).'),
        size: 289_792,
      },
      {
        ...base,
        id: 'sample-plugin',
        name: 'Sample plugin',
        kind: 'scripts',
        description: text('A sample plugin that needs the hook (mock data).'),
        needs: ['SampleHook.dll'],
        missingNeeds: ['SampleHook.dll'],
        state: 'update',
        installedVersion: 'v0.9.0',
      },
      {
        ...base,
        id: 'sample-coop',
        name: 'Sample co-op',
        kind: 'multiplayer',
        description: text('A sample co-op mod put in the folder by hand (mock data).'),
        state: 'byHand',
      },
    ],
  }
}
