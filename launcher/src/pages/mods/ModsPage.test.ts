import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import { LANGS, i18n } from '../../lib/i18n/index.svelte'
import { testBackend, type TestBackendOptions } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'
import type { ModStatus } from '../../lib/backend/types'
import { settle } from '../../lib/backend/mock/mods'
import { KIND_ORDER, WAITS_TEXT } from '../../lib/state/modsView'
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
})

afterEach(() => {
  vi.restoreAllMocks()
})

/** The app on the mock's sample mods, on the Mods page. */
/** Says yes to what an update of `name` changes. */
async function agree(name: string) {
  const box = await screen.findByRole('dialog', { name })
  await userEvent.setup().click(within(box).getByRole('button', { name: /^(Update|Repair)$/ }))
}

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
  await screen.findAllByText('Sample hook')
  return t
}

const row = (id: string): HTMLElement => document.querySelector<HTMLElement>(`[data-mod="${id}"]`)!

type Section = 'Installed' | 'Browse' | 'Updates' | 'Profiles' | 'Recovery' | 'Load order'

/** Opens a section of the page. */
async function go(section: Section): Promise<void> {
  const nav = within(screen.getByRole('navigation', { name: 'Sections of the page' }))
  await userEvent.setup().click(nav.getByRole('button', { name: new RegExp(`^${section}`) }))
}

const shownMods = (): (string | undefined)[] =>
  [...document.querySelectorAll<HTMLElement>('.list [data-mod]')].map((li) => li.dataset.mod)

/** Presses a mod in the list of its section: its card, beside, says all there is to know of it. */
async function choose(id: string) {
  const mod = stores.mods.report!.mods.find((m) => m.id === id)!
  if (!row(id)) await go(mod.state === 'notInstalled' ? 'Browse' : 'Installed')
  await userEvent.setup().click(row(id).querySelector<HTMLButtonElement>('button.open')!)
  return within(screen.getByTestId('mod-card'))
}

describe('the Mods page', () => {
  test('what is there, whoever put it there, then what can be had, each in its section, with the mods folder', async () => {
    await openMods()
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Mods')
    const shelves = () =>
      [...document.querySelectorAll<HTMLElement>('.list section')].map((s) => s.getAttribute('aria-label'))
    expect(shelves()).toEqual(['Installed', 'Imported mods', 'Other mods in the folder'])
    expect(shownMods()).toEqual(['sample-hook', 'sample-plugin', 'sample-coop', 'import-sample-lights'])
    expect(screen.getByText('Good to know')).toBeInTheDocument()
    expect(screen.getByTestId('mods-folder')).toHaveTextContent('C:\\Example\\Mandy\\bin\\mods')
    expect(screen.getByTestId('mods-summary')).toHaveTextContent('5 installed · 2 to install · 1 not installable yet')

    const nav = within(screen.getByRole('navigation', { name: 'Sections of the page' }))
    expect(nav.getAllByRole('button').map((b) => b.textContent!.replace(/\s+/g, ' ').trim())).toEqual([
      'Installed 5',
      'Browse',
      'Updates 1',
      'Profiles',
      'Recovery',
      'Load order',
    ])
    await go('Browse')
    expect(nav.getByRole('button', { name: 'Browse' })).toHaveAttribute('aria-pressed', 'true')
    expect(shelves()).toEqual(['To install', 'Not verified yet', 'Not installable yet', 'Your sources'])
    await go('Updates')
    expect(shelves()).toEqual(['Ready to update', 'Version history'])
    expect(shownMods()).toEqual(['sample-plugin'])
    await userEvent.setup().click(within(row('sample-plugin')).getByRole('button', { name: 'Update' }))
    await agree('Sample plugin')
    expect(await screen.findByText('Your mods are at the version the launcher has.')).toBeInTheDocument()
    expect(nav.getByRole('button', { name: 'Updates' })).toBeInTheDocument()
  })

  test('the search looks in every section, in names and in files, and a section ends it', async () => {
    await openMods()
    const user = userEvent.setup()
    const box = screen.getByRole('searchbox', { name: 'Search mods and their files' })
    await user.type(box, 'sample CAMERA')
    expect(shownMods()).toEqual(['sample-camera'])
    await user.clear(box)
    await user.type(box, 'pages.dat')
    expect(shownMods()).toEqual(['sample-hook'])
    await user.clear(box)
    await user.type(box, 'lua')
    expect(shownMods()).toEqual(['import-sample-lights'])
    await user.clear(box)
    await user.type(box, 'myown')
    expect(screen.getByText('MyOwnMod.asi')).toBeInTheDocument()
    await user.type(box, ' nowhere')
    expect(screen.getByText('No mod, and no file of one, is called “myown nowhere”.')).toBeInTheDocument()
    await user.keyboard('{Escape}')
    expect(box).toHaveValue('')
    expect(shownMods()).toHaveLength(4)
    await user.type(box, 'road')
    await go('Installed')
    expect(box).toHaveValue('')
    expect(shownMods()).toHaveLength(4)
  })

  test('with nothing there, the list of what can be installed comes first', async () => {
    const t = testBackend()
    const status = t.backend.commands.modsStatus
    t.backend.commands.modsStatus = async (exe) => {
      const report = await status(exe)
      return { ...report, mods: report.mods.filter((m) => m.state === 'notInstalled'), imported: [], others: [] }
    }
    render(App, { backend: t.backend, motionEnv: env() })
    await userEvent.setup().click(await screen.findByRole('tab', { name: 'Mods' }))
    expect(await screen.findByText('Sample camera')).toBeInTheDocument()
    await go('Installed')
    expect(screen.getByText('No mod here yet. Browse has the ones you can install.')).toBeInTheDocument()
  })

  test('a mod without a checked hash has no download button, and its card says why it waits', async () => {
    await openMods()
    await go('Browse')
    expect(within(row('sample-menu')).queryByRole('button', { name: 'Install' })).toBeNull()
    const card = await choose('sample-menu')
    expect(card.getByText(/we still have to read it and try it in the game/)).toBeInTheDocument()
    expect(card.queryByRole('button', { name: 'Install' })).toBeNull()
    expect(card.getByRole('button', { name: 'Official page' })).toBeInTheDocument()
  })

  test('a mod we used in the game says so, with the version; one we did not says that too', async () => {
    await openMods()
    expect(within(row('sample-hook')).getByText('Verified')).toBeInTheDocument()
    expect((await choose('sample-hook')).getByText('Yes, with Mandy 2.2.0')).toBeInTheDocument()
    expect((await choose('sample-camera')).getByText('Not yet')).toBeInTheDocument()
    expect(within(row('sample-camera')).queryByText('Verified')).toBeNull()
  })

  test('Install downloads only on the click, then shows the mod installed', async () => {
    const t = await openMods()
    await go('Browse')
    expect(t.calls.installMod).toBeUndefined()
    await userEvent.setup().click(within(row('sample-road')).getByRole('button', { name: 'Install' }))
    expect(t.calls.installMod).toEqual([[stores.settings.config.paths.leonidaExe, 'sample-road', null]])
    // Its row went to another section with the button that was pressed: its card stays, and the keyboard is on it.
    const card = within(screen.getByTestId('mod-card'))
    expect(await card.findByRole('button', { name: 'Remove' })).toBeInTheDocument()
    expect(card.getByRole('heading', { name: 'Sample road' })).toBeInTheDocument()
    expect(row('sample-road')).toBeNull()
    await waitFor(() => expect(screen.getByTestId('mod-card')).toHaveFocus())
    await go('Installed')
    expect(shownMods()).toContain('sample-road')
  })

  test('one nobody here tried is asked about before it is installed, from the list and from its card', async () => {
    const t = await openMods()
    await go('Browse')
    const user = userEvent.setup()
    const card = () => within(screen.getByTestId('mod-card'))
    await user.click(within(row('sample-camera')).getByRole('button', { name: 'Install' }))
    expect(card().getByText('We have not seen it work in the game yet. Install it anyway?')).toBeInTheDocument()
    expect(card().getByRole('button', { name: 'Install anyway' })).toHaveFocus()
    await user.click(card().getByRole('button', { name: 'Cancel' }))
    expect(card().queryByText(/Install it anyway/)).toBeNull()
    expect(t.calls.installMod).toBeUndefined()

    await user.click(card().getByRole('button', { name: 'Install' }))
    expect(t.calls.installMod).toBeUndefined()
    await user.click(card().getByRole('button', { name: 'Install anyway' }))
    expect(t.calls.installMod).toEqual([[stores.settings.config.paths.leonidaExe, 'sample-camera', null]])
    expect(await card().findByRole('button', { name: 'Remove' })).toBeInTheDocument()
    // The question went with its buttons: the keyboard is still on the card.
    await waitFor(() => expect(screen.getByTestId('mod-card')).toHaveFocus())
  })

  test('from the keyboard: Tab goes over the list and chooses nothing, Enter opens the card and its buttons follow', async () => {
    await openMods()
    await go('Browse')
    const user = userEvent.setup()
    const title = () => within(screen.getByTestId('mod-card')).getByRole('heading').textContent
    await choose('sample-road')
    const open = (id: string) => row(id).querySelector<HTMLButtonElement>('button.open')!
    for (let i = 0; i < 16 && document.activeElement !== open('sample-camera'); i++) await user.tab()
    expect(open('sample-camera')).toHaveFocus()
    expect(title()).toBe('Sample road')

    await user.keyboard('{Enter}')
    expect(title()).toBe('Sample camera')
    expect(screen.getByTestId('mod-card')).toHaveFocus()
    await user.tab()
    expect(within(screen.getByTestId('mod-card')).getByRole('button', { name: 'Install' })).toHaveFocus()
    await user.tab()
    expect(within(screen.getByTestId('mod-card')).getByRole('button', { name: 'Official page' })).toHaveFocus()
    expect(title()).toBe('Sample camera')
    // Escape goes back to the list, on the same mod.
    await user.keyboard('{Escape}')
    expect(open('sample-camera')).toHaveFocus()
  })

  test('the card says which keys Mandy already uses, and that a newer version is out', async () => {
    await openMods()
    const card = await choose('sample-camera')
    expect(card.getByText("F7 also switches Mandy's first person.")).toBeInTheDocument()
    expect(card.getByText(/The version here is v1\.0\.0\. Its author has released v1\.2\.0/)).toBeInTheDocument()
  })

  test('a mod put there by hand cannot be removed by the launcher; a missing file nothing here brings is named', async () => {
    await openMods()
    expect(within(row('sample-coop')).getByText('Installed by hand')).toBeInTheDocument()
    const coop = await choose('sample-coop')
    expect(coop.queryByRole('button', { name: 'Remove' })).toBeNull()
    expect(coop.getByText(/the launcher does not know its version/)).toBeInTheDocument()
    const plugin = await choose('sample-plugin')
    expect(plugin.getByText(/needs SampleBase\.dll in the mods folder/)).toBeInTheDocument()
    expect(within(row('sample-plugin')).getByRole('button', { name: 'Update' })).toBeInTheDocument()
  })

  test('a source the player adds: what it offers is downloaded, then asked about like any import', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await go('Browse')
    const card = within(screen.getByRole('region', { name: 'Your sources' }))
    expect(card.queryByRole('listitem'), 'the launcher proposes none').toBeNull()
    expect(t.calls.modSourceOffers).toBeUndefined()
    const field = card.getByRole('textbox', { name: 'Address of the source' })
    await user.type(field, 'refused.example{Enter}')
    expect(await screen.findByText('No list of mods the launcher can read is at this address.')).toBeInTheDocument()
    await user.clear(field)
    await user.type(field, 'example.com/list.json{Enter}')
    expect(await card.findByText('example.com/list.json')).toBeInTheDocument()
    expect(field).toHaveValue('')
    expect(card.getAllByRole('button', { name: 'Download' })).toHaveLength(1)
    await user.click(card.getByRole('button', { name: 'Download', description: /^Beach camp/ }))
    const box = await screen.findByRole('dialog', { name: 'camp' })
    expect(box).toHaveAccessibleDescription(/Mandy did not check it/)
    expect(t.calls.importMod).toBeUndefined()
    await user.click(within(box).getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(t.calls.forgetSourceMod).toHaveLength(1))
    await user.click(card.getByRole('button', { name: 'Its page', description: /^Night drive/ }))
    expect(t.calls.openSourceModPage!.at(-1)).toEqual(['example.com/list.json', 'drive'])
    await user.click(card.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(card.queryByRole('listitem')).toBeNull())
  })

  test('before an update: which files it adds, replaces, keeps and removes; Cancel changes nothing', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    const ask = async () => {
      await user.click(within(row('sample-plugin')).getByRole('button', { name: 'Update' }))
      return screen.findByRole('dialog', { name: 'Sample plugin' })
    }
    const box = await ask()
    expect(box).toHaveAccessibleDescription('Version v0.9.0 becomes v1.0.0. Undo brings it back.')
    for (const title of ['Added', 'Replaced', 'Removed', 'Kept as you have them']) {
      expect(within(box).getByRole('list', { name: title })).toBeInTheDocument()
    }
    await user.keyboard('{Escape}')
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Sample plugin' })).toBeNull())
    expect(t.calls.installMod).toBeUndefined()
    expect(t.calls.forgetModChanges).toHaveLength(1)
    await ask()
    await agree('Sample plugin')
    await waitFor(() => expect(t.calls.installMod!.at(-1)!.slice(1)).toEqual(['sample-plugin', 'sample-plugin']))
  })

  /** The samples with one that runs on the hook, and commands that keep what is there. */
  async function openWithPlugin(hook: Partial<ModStatus>, plugin: Partial<ModStatus>) {
    const t = await openMods()
    const report = stores.mods.report!
    let now = report.mods.map((m) =>
      m.id === 'sample-hook'
        ? { ...m, ...hook }
        : m.id === 'sample-road'
          ? { ...m, needs: ['SampleHook.dll'], needsMods: ['sample-hook'], ...plugin }
          : m,
    )
    const answer = () => Promise.resolve({ report: { ...report, mods: settle(now) }, kept: [] })
    const done: string[] = []
    const set = (id: string, over: Partial<ModStatus>) => {
      now = now.map((m) => (m.id === id ? { ...m, ...over } : m))
    }
    t.backend.commands.modsStatus = () => answer().then((outcome) => outcome.report)
    t.backend.commands.installMod = (_exe, id) => {
      done.push(`install ${id}`)
      set(id, { state: 'installed', files: [`${id}.dll`] })
      return answer()
    }
    t.backend.commands.removeMod = (_exe, id) => {
      done.push(`remove ${id}`)
      set(id, { state: 'notInstalled', files: [] })
      return answer()
    }
    t.backend.commands.switchMods = (_exe, files, on) => {
      done.push(`${on ? 'on' : 'off'} ${files.join()}`)
      set('sample-hook', { off: !on })
      return answer()
    }
    await stores.mods.refresh()
    return done
  }
  const AWAY = { state: 'notInstalled' as const, installedVersion: null, files: [] }
  const THERE = { state: 'installed' as const, files: ['SampleRoad.dll'] }

  test('a mod that needs another says so in the list; its card opens first, then one press installs both', async () => {
    const done = await openWithPlugin(AWAY, {})
    await go('Browse')
    const user = userEvent.setup()
    expect(within(row('sample-road')).getByText('+ Sample hook')).toBeInTheDocument()
    await user.click(within(row('sample-road')).getByRole('button', { name: 'Install' }))
    expect(done).toEqual([])
    const card = within(screen.getByTestId('mod-card'))
    expect(card.getByText('Also needs')).toBeInTheDocument()
    const both = card.getByRole('button', { name: 'Install with Sample hook' })
    expect(both).toHaveFocus()
    // It stands out: the next press is there.
    expect(screen.getByTestId('mod-card')).toHaveClass('pointed')
    await user.click(both)
    await waitFor(() => expect(done).toEqual(['install sample-hook', 'install sample-road']))
    await go('Installed')
    expect(within(row('sample-road')).queryByText(/Sample hook/)).toBeNull()
  })

  test('with its card open already, one press on the row installs both, and its button says so', async () => {
    const done = await openWithPlugin(AWAY, {})
    await go('Browse')
    const user = userEvent.setup()
    expect(within(row('sample-road')).getByRole('button', { name: 'Install' })).toBeInTheDocument()
    // The only one of its kind: its card is open without having been asked for.
    await user.click(screen.getByRole('button', { name: 'Driving' }))
    const both = within(row('sample-road')).getByRole('button', { name: 'Install with Sample hook' })
    expect(within(row('sample-road')).queryByRole('button', { name: 'Install' })).toBeNull()
    await user.click(both)
    await waitFor(() => expect(done).toEqual(['install sample-hook', 'install sample-road']))
    expect(screen.getByTestId('mod-card')).not.toHaveClass('pointed')
  })

  test('while what it needs is installed, the mod that was asked for shows how far it is', async () => {
    const done = await openWithPlugin(AWAY, {})
    await go('Browse')
    const user = userEvent.setup()
    let finish = () => {}
    const real = stores.commands.installMod
    stores.commands.installMod = async (exe, id, digest) => {
      if (id === 'sample-hook') await new Promise<void>((go) => (finish = go))
      return real(exe, id, digest)
    }
    await user.click(within(row('sample-road')).getByRole('button', { name: 'Install' }))
    await user.click(within(screen.getByTestId('mod-card')).getByRole('button', { name: 'Install with Sample hook' }))
    expect(await within(row('sample-road')).findByRole('button', { name: 'Working…' })).toBeDisabled()
    expect(within(screen.getByTestId('mod-card')).getByText('Installing Sample hook…')).toBeInTheDocument()
    finish()
    await waitFor(() => expect(done).toEqual(['install sample-hook', 'install sample-road']))
  })

  test('a mod whose base is missing or off says it does not work, and one press puts that right', async () => {
    const user = userEvent.setup()
    const done = await openWithPlugin(AWAY, THERE)
    expect(within(row('sample-road')).getByText('Does not work: Sample hook is missing')).toHaveClass('warn')
    const card = await choose('sample-road')
    expect(card.getByText('Does not work: Sample hook is missing')).toBeInTheDocument()
    await user.click(card.getByRole('button', { name: 'Install Sample hook' }))
    await waitFor(() => expect(done).toEqual(['install sample-hook']))
    expect(within(row('sample-road')).queryByText(/Does not work/)).toBeNull()

    await user.click(screen.getByRole('switch', { name: 'Sample hook on' }))
    expect(await within(row('sample-road')).findByText('Does not work: Sample hook is off')).toBeInTheDocument()
    await user.click(within(row('sample-road')).getByRole('button', { name: 'Turn Sample hook on' }))
    await waitFor(() => expect(done.at(-1)).toBe('on sample-hook.dll'))
    expect(within(row('sample-road')).queryByText(/Does not work/)).toBeNull()
  })

  test('removing what other mods run on names them and asks first', async () => {
    const done = await openWithPlugin({}, THERE)
    const user = userEvent.setup()
    const card = await choose('sample-hook')
    await user.click(card.getByRole('button', { name: 'Remove' }))
    expect(card.getByText('Without it, these mods stop working: Sample road. Remove it anyway?')).toBeInTheDocument()
    expect(done).toEqual([])
    await user.click(card.getByRole('button', { name: 'Remove anyway' }))
    await waitFor(() => expect(done).toEqual(['remove sample-hook']))
    // One nothing runs on goes at once.
    await user.click((await choose('sample-road')).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(done.at(-1)).toBe('remove sample-road'))
  })

  test('a base put there by hand is said to have an unknown version', async () => {
    await openWithPlugin({ state: 'byHand' }, THERE)
    expect(
      (await choose('sample-road')).getByText(/It runs on Sample hook, which you put there by hand/),
    ).toBeInTheDocument()
  })

  test('the card says who made the mod, its version, its size and its licence', async () => {
    await openMods()
    expect((await choose('sample-camera')).getByText('by sample-author · v1.0.0 · 283 KiB · MIT')).toBeInTheDocument()
    expect((await choose('sample-plugin')).getByText(/v0\.9\.0 → v1\.0\.0/)).toBeInTheDocument()
    i18n.setLang('fr')
    expect(await screen.findByText(/^par sample-author/)).toBeInTheDocument()
  })

  test('Official page opens the mod by its id', async () => {
    const t = await openMods()
    await userEvent.setup().click((await choose('sample-hook')).getByRole('button', { name: 'Official page' }))
    expect(t.calls.openModPage).toEqual([['sample-hook']])
  })

  test('a kind shows its own mods only; the card follows when the chosen one is hidden', async () => {
    await openMods()
    await go('Browse')
    const user = userEvent.setup()
    await choose('sample-road')
    await user.click(screen.getByRole('button', { name: 'Camera' }))
    expect(shownMods()).toEqual(['sample-camera'])
    expect(within(screen.getByTestId('mod-card')).getByRole('heading', { name: 'Sample camera' })).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'All' }))
    expect(within(screen.getByTestId('mod-card')).getByRole('heading', { name: 'Sample road' })).toBeInTheDocument()
  })

  test('with no mod there, the profiles have nothing to keep and are not shown', async () => {
    const t = await openMods()
    await go('Profiles')
    expect(screen.getByRole('button', { name: 'New' })).toBeInTheDocument()
    const report = stores.mods.report!
    t.backend.commands.modsStatus = () =>
      Promise.resolve({
        ...report,
        mods: report.mods.filter((m) => m.state === 'notInstalled'),
        imported: [],
        others: [],
        profiles: { active: 'Default', saved: [], pending: false },
      })
    await stores.mods.refresh()
    expect(await screen.findByText('A profile keeps which mods are on. Install one first.')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'New' })).toBeNull()
  })
})

/** The catalogue the launcher ships (src-tauri/catalogue/mods.json), as the page shows it. */
describe('the shipped catalogue', () => {
  const catalogue = JSON.parse(readFileSync(join(process.cwd(), 'src-tauri', 'catalogue', 'mods.json'), 'utf8')) as {
    mods: {
      id: string
      name: string
      kind: string
      repo: string
      licence: string
      withdrawn?: boolean
      waits?: string
      tried?: string
      key?: string
      keys?: string[]
      pitch: Record<string, string>
      description: Record<string, string>
      assets: { sha256: string }[]
    }[]
  }

  test('every mod has its texts in the six languages and a kind the page knows', () => {
    for (const mod of catalogue.mods) {
      for (const lang of LANGS) {
        expect(mod.description[lang]?.trim().length, `${mod.id} ${lang}`).toBeGreaterThan(20)
        expect(mod.pitch[lang]?.trim().length, `${mod.id} ${lang}`).toBeGreaterThan(7)
      }
      expect(KIND_ORDER).toContain(mod.kind)
      if (!mod.withdrawn) expect(mod.licence, mod.id).toMatch(/^[A-Z][A-Za-z0-9.-]+$/)
    }
  })

  test('a mod that cannot be installed yet says why, and is not said to be tried', () => {
    for (const mod of catalogue.mods) {
      const pending = mod.assets.some((asset) => asset.sha256.length !== 64)
      expect(Object.keys(WAITS_TEXT).includes(mod.waits ?? ''), mod.id).toBe(pending)
      if (pending) expect(mod.tried, mod.id).toBeUndefined()
    }
  })

  test('the key a card gives is one the mod reads, and its description names it as the player’s keyboard does', () => {
    const say = (id: string) => ({ 'mods.key.end': 'Fin', 'mods.key.home': 'Origine', 'mods.key.delete': 'Suppr' })[id]
    for (const mod of catalogue.mods.filter((m) => m.key && !m.withdrawn)) {
      for (const key of mod.key!.split(', ')) {
        expect(mod.keys, mod.id).toContain(key.replaceAll(' ', ''))
        if (key.includes('+') || key.startsWith('Page')) continue
        expect(mod.description.fr, `${mod.id} ${key}`).toMatch(
          new RegExp(`\\b${say(`mods.key.${key.toLowerCase()}`) ?? key}\\b`),
        )
      }
    }
  })

  test('French descriptions keep the no-break space before : ; ? ! and the typographic apostrophe', () => {
    for (const mod of catalogue.mods) {
      const fr = `${mod.pitch.fr} ${mod.description.fr}`
      expect(fr, mod.id).not.toMatch(/ [:;?!]/)
      expect(fr, mod.id).not.toMatch(/'/)
    }
  })

  test('French descriptions speak to the player as the launcher does', () => {
    for (const mod of catalogue.mods) expect(mod.description.fr, mod.id).not.toMatch(/\b(vous|votre|vos)\b/i)
  })
})

describe('what can be done with the mods that are there', () => {
  test('a mod that is there can be asked for its newer version, one that is not cannot', async () => {
    const t = await openMods()
    const there = stores.mods.report!.mods.find((m) => m.state !== 'notInstalled')!
    const absent = stores.mods.report!.mods.find((m) => m.state === 'notInstalled')!
    expect((await choose(absent.id)).queryByRole('button', { name: 'Newer version?' })).toBeNull()
    const card = await choose(there.id)
    await userEvent.setup().click(card.getByRole('button', { name: 'Newer version?' }))
    expect(await card.findByRole('status')).toHaveTextContent(/^v9\.1\.0 is out\./)
    expect(t.calls.checkModRelease).toHaveLength(1)
  })

  test('a mod is turned off and on again without leaving the folder, the player’s own ones too', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await user.click(screen.getByRole('switch', { name: 'Sample hook on' }))
    expect(t.calls.switchMods!.at(-1)!.slice(1)).toEqual([['SampleHook.dll'], false])
    expect(row('sample-hook')).toHaveTextContent('Off')
    await user.click(screen.getByRole('switch', { name: 'MyOwnMod.asi on' }))
    expect(screen.getByRole('switch', { name: 'MyOwnMod.asi on' })).toHaveAttribute('aria-checked', 'false')
    // A mod that is not there has nothing to switch.
    await go('Browse')
    expect(within(row('sample-camera')).queryByRole('switch')).toBeNull()
  })

  test('a profile is made with every mod off, renamed, and deleted once asked', async () => {
    const t = await openMods()
    await go('Profiles')
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'New' }))
    await user.type(screen.getByRole('textbox', { name: 'Name of the profile' }), 'Racing{Enter}')
    expect(t.calls.modProfile!.at(-1)!.slice(1)).toEqual([{ kind: 'create', name: 'Racing' }, 'Default'])
    await go('Installed')
    for (const name of ['Sample hook on', 'MyOwnMod.asi on']) {
      expect(screen.getByRole('switch', { name })).toHaveAttribute('aria-checked', 'false')
    }
    await go('Profiles')
    await user.click(screen.getByRole('button', { name: 'Rename' }))
    const field = screen.getByRole('textbox', { name: 'Name of the profile' })
    expect(field).toHaveValue('Racing')
    await user.clear(field)
    await user.type(field, 'Track{Enter}')
    await user.click(screen.getByRole('button', { name: 'Delete' }))
    expect(screen.getByText(/Delete the profile Track\?/)).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Delete' }))
    expect(t.calls.modProfile!.at(-1)!.slice(1)).toEqual([{ kind: 'delete' }, 'Track'])
    // The one there is from the start cannot be renamed nor deleted.
    expect(screen.queryByRole('button', { name: 'Rename' })).toBeNull()
  })

  test('the last change is taken back, and the button says which one that is', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull()
    await user.click(screen.getByRole('switch', { name: 'Sample hook on' }))
    await user.click((await choose('sample-plugin')).getByRole('button', { name: 'Remove' }))
    const undo = () => screen.getByRole('button', { name: 'Undo' })
    expect(undo()).toHaveAccessibleDescription('Last change: Sample plugin removed')
    await user.click(undo())
    expect(t.calls.undoModChange).toEqual([[stores.settings.config.paths.leonidaExe]])
    expect(row('sample-plugin')).not.toBeNull()
    expect(screen.getByText('Done: your mods are as they were before.')).toBeInTheDocument()
    expect(undo()).toHaveAccessibleDescription('Last change: Sample hook turned off')
    // The folder is no longer as that change left it: said, and nothing else.
    t.backend.commands.undoModChange = () => Promise.reject(new Error('[mod-since] The mods folder is no longer'))
    await user.click(undo())
    expect(await screen.findByText(/Something else changed these files since/)).toBeInTheDocument()
  })

  test('Recovery: play without mods, turn the last one off, or go back to those of the last good game', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await go('Recovery')
    const card = within(screen.getByRole('region', { name: 'Recovery' }))
    await user.click(card.getByRole('switch', { name: 'Play without mods' }))
    expect(stores.settings.config.launch.withoutMods).toBe(true)
    expect(screen.getByTestId('mods-summary')).toHaveTextContent('Mods are off: PLAY starts the game without them')
    expect(t.calls.switchMods, 'no file moves').toBeUndefined()
    await user.click(card.getByRole('switch', { name: 'Play without mods' }))
    expect(stores.settings.config.launch.withoutMods).toBe(false)

    await user.click(card.getByRole('button', { name: 'Turn off', description: /Sample hook/ }))
    expect(t.calls.switchMods!.at(-1)!.slice(1)).toEqual([['SampleHook.dll'], false])
    const back = card.getByRole('button', { name: 'Go back' })
    expect(back).toHaveAccessibleDescription(
      /Turns on: Sample plugin\. Turns off: MyOwnMod\.asi\. No longer here: gone\.dll\./,
    )
    await user.click(back)
    expect(t.calls.backToGoodMods).toHaveLength(1)
    expect(await card.findByText(/The same mods are on now\./)).toBeInTheDocument()
    expect(back).toBeDisabled()
    await user.click(card.getByRole('button', { name: 'Undo' }))
    expect(stores.mods.report!.others[0]!.enabled).toBe(true)
  })

  test('Load order: a mod goes up or down, the focus with it, and by name again', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await go('Load order')
    const card = within(screen.getByRole('region', { name: 'Load order' }))
    const rows = () => within(card.getAllByRole('list')[0]!).getAllByRole('listitem')
    expect(card.getByText('Loaded by ViceHook.dll, which decides when.')).toBeInTheDocument()
    expect(card.queryByRole('button', { name: 'Move Sample plugin up' })).toBeNull()
    expect(card.queryByRole('button', { name: 'By name again' })).toBeNull()
    expect(card.getByRole('button', { name: 'Move MyOwnMod.asi up' })).toBeDisabled()
    await user.click(card.getByRole('button', { name: 'Move Sample hook up' }))
    expect(t.calls.saveModOrder!.at(-1)![1]).toEqual(['SampleHook.dll', 'MyOwnMod.asi', 'z.dll'])
    await waitFor(() => expect(rows()[0]).toHaveTextContent('Sample hook'))
    expect(card.getByRole('status')).toHaveTextContent('Sample hook: 1 of 3')
    // It is the first now, and can only go down.
    await waitFor(() => expect(card.getByRole('button', { name: 'Move Sample hook down' })).toHaveFocus())
    await user.click(card.getByRole('button', { name: 'By name again' }))
    expect(t.calls.saveModOrder!.at(-1)![1]).toBeNull()
    await waitFor(() => expect(rows()[0]).toHaveTextContent('MyOwnMod.asi'))
  })

  test('after a game that ended with an error with mods on, one without them is offered, once', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    expect(screen.queryByText(/The last game ended with an error/)).toBeNull()
    const report = stores.mods.report!
    const failed = { ...report, recovery: { ...report.recovery, failed: true } }
    t.backend.commands.modsStatus = () => Promise.resolve(failed)
    await stores.mods.refresh()
    await user.click(await screen.findByRole('button', { name: 'Not now' }))
    expect(screen.queryByText(/The last game ended with an error/)).toBeNull()
    expect(t.calls.modsFailureSeen).toHaveLength(1)
    await stores.mods.refresh()
    const offer = within(await screen.findByRole('group', { name: /The last game ended with an error/ }))
    await user.click(offer.getByRole('button', { name: 'Play without mods' }))
    expect(stores.settings.config.launch.withoutMods).toBe(true)
    expect(screen.queryByText(/The last game ended with an error/)).toBeNull()
  })

  test('a mod’s own settings open under its row, and are written only once saved', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    const toggle = screen.getByRole('button', { name: 'Settings of Sample hook' })
    expect(toggle).toHaveAttribute('aria-expanded', 'false')
    expect(screen.queryByRole('button', { name: 'Settings of Sample plugin' })).toBeNull()
    await user.click(toggle)
    expect(toggle).toHaveAttribute('aria-expanded', 'true')
    const sheet = within(await screen.findByRole('region', { name: 'Settings of Sample hook' }))
    const save = () => sheet.getByRole('button', { name: 'Save' })
    const speed = () => sheet.getByRole('textbox', { name: 'Main: Speed' })
    expect(await sheet.findByText('SampleHook.ini')).toBeInTheDocument()
    expect(save()).toBeDisabled()
    await user.click(sheet.getByRole('switch', { name: 'Main: Enabled' }))
    await user.clear(speed())
    await user.type(speed(), 'fast')
    expect(speed()).toHaveAttribute('aria-invalid', 'true')
    expect(save()).toBeDisabled()
    await user.clear(speed())
    await user.type(speed(), '2.5')
    expect(t.calls.saveModSettings).toBeUndefined()
    await user.click(save())
    const [, files, file, changes] = t.calls.saveModSettings!.at(-1)!
    expect([files, (file as { path: string }).path]).toEqual([['SampleHook.dll'], 'SampleHook.ini'])
    expect(changes).toEqual([
      { section: 'Main', key: 'Enabled', nth: 0, value: 'False' },
      { section: 'Main', key: 'Speed', nth: 0, value: '2.5' },
    ])
    expect(await screen.findByText('Settings of Sample hook saved.')).toBeInTheDocument()
    await waitFor(() => expect(save()).toBeDisabled())
    expect(speed()).toHaveValue('2.5')

    // The file is another one by now: said, and what was typed stays.
    t.backend.commands.saveModSettings = () => Promise.reject(new Error('[mod-since] The file changed'))
    await user.clear(speed())
    await user.type(speed(), '3')
    await user.click(save())
    expect(await screen.findByText(/Something else changed these files since/)).toBeInTheDocument()
    expect(speed()).toHaveValue('3')
    await user.click(sheet.getByRole('button', { name: 'Discard' }))
    expect(speed()).toHaveValue('2.5')
    await user.click(toggle)
    expect(screen.queryByRole('region', { name: 'Settings of Sample hook' })).toBeNull()
  })

  test('an update keeps the version before it: the player goes back to it, and can empty what is kept', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await go('Updates')
    const versions = () => within(screen.getByRole('region', { name: 'Version history' }))
    expect(versions().getByText('None yet.')).toBeInTheDocument()
    await user.click(within(row('sample-plugin')).getByRole('button', { name: 'Update' }))
    await agree('Sample plugin')
    expect(await versions().findByText(/^\s*v0\.9\.0 · replaced now/)).toBeInTheDocument()
    await user.click(versions().getByRole('button', { name: 'Go back to it', description: /^Sample plugin/ }))
    expect(t.calls.modVersionBack!.at(-1)![1]).toBe('sample-plugin')
    expect(stores.mods.report!.mods.find((m) => m.id === 'sample-plugin')).toMatchObject({
      installedVersion: 'v0.9.0',
      state: 'update',
    })
    expect(versions().getByText(/v1\.0\.0 · replaced/)).toBeInTheDocument()
    expect(versions().getByText(/take 3\.0 MiB on your disk, 512 MiB at the most|take 3 MiB/)).toBeInTheDocument()

    await user.click(versions().getByRole('button', { name: 'Empty' }))
    expect(t.calls.clearModHistory).toBeUndefined()
    expect(versions().getByText(/you can no longer undo/)).toBeInTheDocument()
    await user.click(versions().getByRole('button', { name: 'Empty' }))
    expect(t.calls.clearModHistory).toHaveLength(1)
    expect(versions().getByText('None yet.')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull()
  })

  test('a change of profile that was cut short is put back before anything else', async () => {
    const t = await openMods()
    await go('Profiles')
    const report = stores.mods.report!
    t.backend.commands.modsStatus = () =>
      Promise.resolve({ ...report, profiles: { active: 'Default', saved: [], pending: true } })
    await stores.mods.refresh()
    await userEvent.setup().click(await screen.findByRole('button', { name: 'Put it back' }))
    expect(t.calls.modProfile!.at(-1)!.slice(1)).toEqual([{ kind: 'restore' }, 'Default'])
  })
})
