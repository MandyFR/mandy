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

/** Presses a mod in the list: its card, beside, says all there is to know of it. */
async function choose(id: string) {
  await userEvent.setup().click(row(id).querySelector<HTMLButtonElement>('button.open')!)
  return within(screen.getByTestId('mod-card'))
}

describe('the Mods page', () => {
  test('what is there first, then what we tried, what we did not, what cannot be had yet, with the mods folder', async () => {
    await openMods()
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Mods')
    const shelves = [...document.querySelectorAll<HTMLElement>('.list section')].map((s) =>
      s.getAttribute('aria-label'),
    )
    expect(shelves).toEqual([
      'Installed',
      'Other mods in the folder',
      'To install',
      'Not tried by us',
      'Not installable yet',
    ])
    const there = within(screen.getByRole('region', { name: 'Installed' }))
    expect(there.getAllByRole('listitem').map((li) => li.dataset.mod)).toEqual([
      'sample-hook',
      'sample-plugin',
      'sample-coop',
    ])
    expect(screen.getByText('Good to know')).toBeInTheDocument()
    expect(screen.getByTestId('mods-folder')).toHaveTextContent('C:\\Example\\Mandy\\bin\\mods')
    expect(screen.getByTestId('mods-summary')).toHaveTextContent('3 installed · 2 to install · 1 not installable yet')
  })

  test('a mod without a checked hash has no download button, and its card says why it waits', async () => {
    await openMods()
    expect(within(row('sample-menu')).queryByRole('button', { name: 'Install' })).toBeNull()
    const card = await choose('sample-menu')
    expect(card.getByText(/we still have to read it and try it in the game/)).toBeInTheDocument()
    expect(card.queryByRole('button', { name: 'Install' })).toBeNull()
    expect(card.getByRole('button', { name: 'Official page' })).toBeInTheDocument()
  })

  test('a mod we used in the game says so, with the version; one we did not says that too', async () => {
    await openMods()
    expect(within(row('sample-hook')).getByText('Tried by us')).toBeInTheDocument()
    expect((await choose('sample-hook')).getByText('Yes, with Mandy 2.2.0')).toBeInTheDocument()
    expect(within(row('sample-camera')).queryByText('Tried by us')).toBeNull()
    expect((await choose('sample-camera')).getByText('Not yet')).toBeInTheDocument()
  })

  test('Install downloads only on the click, then shows the mod installed', async () => {
    const t = await openMods()
    expect(t.calls.installMod).toBeUndefined()
    await userEvent.setup().click(within(row('sample-road')).getByRole('button', { name: 'Install' }))
    expect(t.calls.installMod).toEqual([[stores.settings.config.paths.leonidaExe, 'sample-road']])
    const there = within(screen.getByRole('region', { name: 'Installed' }))
    expect(await there.findByText('Sample road')).toBeInTheDocument()
    // Its card is the one shown: what to do with it next is there.
    const card = within(screen.getByTestId('mod-card'))
    expect(card.getByRole('heading', { name: 'Sample road' })).toBeInTheDocument()
    expect(card.getByRole('button', { name: 'Remove' })).toBeInTheDocument()
    // The row went to another shelf with the button that was pressed: the keyboard is still on the mod.
    await waitFor(() => expect(row('sample-road')).toContainElement(document.activeElement as HTMLElement))
  })

  test('one nobody here tried is asked about before it is installed, from the list and from its card', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    const card = () => within(screen.getByTestId('mod-card'))
    await user.click(within(row('sample-camera')).getByRole('button', { name: 'Install' }))
    expect(card().getByText('Nobody here has tried it yet. Install it anyway?')).toBeInTheDocument()
    expect(card().getByRole('button', { name: 'Install anyway' })).toHaveFocus()
    await user.click(card().getByRole('button', { name: 'Cancel' }))
    expect(card().queryByText(/Install it anyway/)).toBeNull()
    expect(t.calls.installMod).toBeUndefined()

    await user.click(card().getByRole('button', { name: 'Install' }))
    expect(t.calls.installMod).toBeUndefined()
    await user.click(card().getByRole('button', { name: 'Install anyway' }))
    expect(t.calls.installMod).toEqual([[stores.settings.config.paths.leonidaExe, 'sample-camera']])
    expect(await card().findByRole('button', { name: 'Remove' })).toBeInTheDocument()
    // The question went with its buttons: the keyboard is still on the card.
    await waitFor(() => expect(screen.getByTestId('mod-card')).toHaveFocus())
  })

  test('from the keyboard: Tab goes over the list and chooses nothing, Enter opens the card and its buttons follow', async () => {
    await openMods()
    const user = userEvent.setup()
    const title = () => within(screen.getByTestId('mod-card')).getByRole('heading').textContent
    await choose('sample-hook')
    const open = (id: string) => row(id).querySelector<HTMLButtonElement>('button.open')!
    for (let i = 0; i < 12 && document.activeElement !== open('sample-camera'); i++) await user.tab()
    expect(open('sample-camera')).toHaveFocus()
    expect(title()).toBe('Sample hook')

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
    expect(within(row('sample-road')).queryByText(/Sample hook/)).toBeNull()
  })

  test('with its card open already, one press on the row installs both, and its button says so', async () => {
    const done = await openWithPlugin(AWAY, {})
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
    const user = userEvent.setup()
    let finish = () => {}
    const real = stores.commands.installMod
    stores.commands.installMod = async (exe, id) => {
      if (id === 'sample-hook') await new Promise<void>((go) => (finish = go))
      return real(exe, id)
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
    const user = userEvent.setup()
    await choose('sample-hook')
    await user.click(screen.getByRole('button', { name: 'Camera' }))
    expect([...document.querySelectorAll<HTMLElement>('[data-mod]')].map((li) => li.dataset.mod)).toEqual([
      'sample-camera',
    ])
    expect(screen.queryByText('MyOwnMod.asi')).toBeNull()
    expect(within(screen.getByTestId('mod-card')).getByRole('heading', { name: 'Sample camera' })).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'All' }))
    expect(within(screen.getByTestId('mod-card')).getByRole('heading', { name: 'Sample hook' })).toBeInTheDocument()
  })

  test('with no mod there, the profiles have nothing to keep and are not shown', async () => {
    const t = await openMods()
    expect(screen.getByRole('button', { name: 'New' })).toBeInTheDocument()
    const report = stores.mods.report!
    t.backend.commands.modsStatus = () =>
      Promise.resolve({
        ...report,
        mods: report.mods.filter((m) => m.state === 'notInstalled'),
        others: [],
        profiles: { active: 'Default', saved: [], pending: false },
      })
    await stores.mods.refresh()
    await waitFor(() => expect(screen.queryByRole('button', { name: 'New' })).toBeNull())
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
    expect(within(row('sample-camera')).queryByRole('switch')).toBeNull()
  })

  test('a profile is made with every mod off, renamed, and deleted once asked', async () => {
    const t = await openMods()
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'New' }))
    await user.type(screen.getByRole('textbox', { name: 'Name of the profile' }), 'Racing{Enter}')
    expect(t.calls.modProfile!.at(-1)!.slice(1)).toEqual([{ kind: 'create', name: 'Racing' }, 'Default'])
    for (const name of ['Sample hook on', 'MyOwnMod.asi on']) {
      expect(screen.getByRole('switch', { name })).toHaveAttribute('aria-checked', 'false')
    }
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

  test('a change of profile that was cut short is put back before anything else', async () => {
    const t = await openMods()
    const report = stores.mods.report!
    t.backend.commands.modsStatus = () =>
      Promise.resolve({ ...report, profiles: { active: 'Default', saved: [], pending: true } })
    await stores.mods.refresh()
    await userEvent.setup().click(await screen.findByRole('button', { name: 'Put it back' }))
    expect(t.calls.modProfile!.at(-1)!.slice(1)).toEqual([{ kind: 'restore' }, 'Default'])
  })
})
