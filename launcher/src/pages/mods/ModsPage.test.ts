import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { render, screen, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import { LANGS, i18n } from '../../lib/i18n/index.svelte'
import { testBackend, type TestBackendOptions } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'
import type { Stores } from '../../lib/state/stores'

function env(): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer: () => () => {},
    listen: () => () => {},
    visible: () => true,
    focused: () => Promise.resolve(true),
    onFocusChanged: () => Promise.resolve(() => {}),
    reducedMotion: () => ({ matches: true, onChange: () => () => {} }),
    minimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
  }
}

let stores: Stores

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mandy.setupSeen', '1')
})

afterEach(() => {
  vi.restoreAllMocks()
})

/** The app on the mock's sample mods, on the Mods page. */
async function openMods(options: TestBackendOptions = {}) {
  const t = testBackend(options)
  render(App, {
    backend: t.backend,
    motionEnv: env(),
    onready: (s: Stores) => {
      stores = s
    },
  })
  await userEvent.setup().click(await screen.findByRole('tab', { name: 'Mods' }))
  await screen.findByText('Sample camera')
  return t
}

const row = (id: string): HTMLElement => document.querySelector<HTMLElement>(`[data-mod="${id}"]`)!

describe('the Mods page', () => {
  test('lists the mods by kind with the warning and the mods folder', async () => {
    await openMods()
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Mods')
    for (const kind of ['Menus', 'Camera', 'Scripts', 'Multiplayer']) {
      expect(screen.getByRole('region', { name: kind })).toBeInTheDocument()
    }
    expect(screen.getByText('Third-party code')).toBeInTheDocument()
    expect(screen.getByTestId('mods-folder')).toHaveTextContent('C:\\Example\\Mandy\\bin\\mods')
    expect(screen.getByTestId('mods-summary')).toHaveTextContent('2 installed · 1 ready to install · 1 coming soon')
  })

  test('a mod without a checked hash says coming soon and has no download button', async () => {
    await openMods()
    const pending = within(row('sample-menu'))
    expect(pending.getByText('Coming soon')).toBeInTheDocument()
    expect(pending.queryByRole('button', { name: 'Install' })).toBeNull()
  })

  test('Install downloads only on the click, then shows the mod installed', async () => {
    const t = await openMods()
    expect(t.calls.installMod).toBeUndefined()
    await userEvent.setup().click(within(row('sample-camera')).getByRole('button', { name: 'Install' }))
    expect(t.calls.installMod).toEqual([[stores.settings.config.paths.leonidaExe, 'sample-camera']])
    expect(await within(row('sample-camera')).findByText('Installed')).toBeInTheDocument()
    expect(within(row('sample-camera')).getByRole('button', { name: 'Remove' })).toBeInTheDocument()
  })

  test('a mod put there by hand cannot be removed by the launcher; a missing hook is named', async () => {
    await openMods()
    expect(within(row('sample-coop')).getByText('Installed by hand')).toBeInTheDocument()
    expect(within(row('sample-coop')).queryByRole('button', { name: 'Remove' })).toBeNull()
    expect(within(row('sample-plugin')).getByText(/needs SampleHook\.dll in the mods folder/)).toBeInTheDocument()
    expect(within(row('sample-plugin')).getByRole('button', { name: 'Update' })).toBeInTheDocument()
  })

  test('Official page opens the mod by its id', async () => {
    const t = await openMods()
    await userEvent.setup().click(within(row('sample-hook')).getByRole('button', { name: 'Official page' }))
    expect(t.calls.openModPage).toEqual([['sample-hook']])
  })
})

/** The catalogue the launcher ships (src-tauri/catalogue/mods.json), as the page shows it. */
describe('the shipped catalogue', () => {
  const catalogue = JSON.parse(readFileSync(join(process.cwd(), 'src-tauri', 'catalogue', 'mods.json'), 'utf8')) as {
    mods: { id: string; name: string; kind: string; repo: string; description: Record<string, string> }[]
  }

  test('every mod has its text in the five languages and a kind the page knows', () => {
    for (const mod of catalogue.mods) {
      for (const lang of LANGS) expect(mod.description[lang]?.trim().length, `${mod.id} ${lang}`).toBeGreaterThan(20)
      expect(['menu', 'camera', 'picture', 'scripts', 'world', 'multiplayer']).toContain(mod.kind)
    }
  })

  test('French descriptions keep the no-break space before : ; ? ! and the typographic apostrophe', () => {
    for (const mod of catalogue.mods) {
      const fr = mod.description.fr!
      expect(fr, mod.id).not.toMatch(/ [:;?!]/)
      expect(fr, mod.id).not.toMatch(/'/)
    }
  })
})
