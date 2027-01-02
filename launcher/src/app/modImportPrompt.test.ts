import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, test } from 'vitest'
import type { ModAnswer, ModLook, ModRefusal } from '../lib/backend/types'
import { LANGS, i18n } from '../lib/i18n/index.svelte'
import { testBackend } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

afterEach(() => i18n.setLang('en'))

const env: MotionEnv = {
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

const PATH = 'D:\\mods\\Tool.zip'

/** The app on its Mods page; what is given to it is `answer` (the mock's own answer without it). */
async function open(answer?: ModAnswer) {
  const t = testBackend(answer ? { commands: { lookAtMod: async () => answer } } : {})
  let stores!: Stores
  render(App, { backend: t.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  const user = userEvent.setup()
  await user.click(await screen.findByRole('tab', { name: 'Mods' }))
  await screen.findAllByText('Sample hook')
  await waitFor(() => expect(t.listeners().files).toBe(1))
  return { t, stores, user, drop: () => t.emit.files({ kind: 'drop', paths: [PATH] }) }
}

const ready = (patch: Partial<ModLook>): ModAnswer => ({
  kind: 'ready',
  look: {
    name: 'Tool',
    version: '',
    from: 'Tool.zip',
    folder: 'C:\\Mandy\\mods',
    files: [{ to: 'Tool.dll', size: 2048, change: 'new' }],
    left: [],
    replaces: null,
    removed: [],
    stays: [],
    listed: null,
    digest: 'abc',
    ...patch,
  },
})
const refused = (patch: Partial<ModRefusal>): ModAnswer => ({
  kind: 'refused',
  refusal: { why: 'program', file: 'tool.exe', owner: null, listed: null, ...patch },
})

describe('a mod dropped on the Mods page', () => {
  test('says what is in it, where it goes and that nobody checked it; Enter says no', async () => {
    const { t, drop, user } = await open()
    t.emit.files({ kind: 'over' })
    expect(await screen.findByTestId('mod-drop')).toHaveTextContent('Drop your mod to look at it')
    drop()
    const box = await screen.findByRole('dialog', { name: 'Tool' })
    expect(box).toHaveAccessibleDescription(/made by someone else, and Mandy did not check it/)
    expect(box).toHaveTextContent('1.2.0 · from Tool.zip · 733 KiB')
    expect(
      within(box)
        .getAllByRole('listitem')
        .map((li) => li.textContent),
    ).toEqual([
      'Tool.asi 305 KiB',
      'Tool.ini 1 KiB',
      'Tool/textures/arrow.dds 85 KiB',
      'Tool/textures/dial.dds 341 KiB',
    ])
    expect(box).toHaveTextContent('C:\\Example\\Mandy\\bin\\mods')
    expect(box).toHaveTextContent('Left out: README.md, LICENSE.txt')
    expect(within(box).getByRole('button', { name: 'Cancel' })).toHaveFocus()
    await user.keyboard('{Enter}')
    expect(screen.queryByRole('dialog', { name: 'Tool' })).toBeNull()
    expect(t.calls.importMod).toBeUndefined()

    drop()
    await user.click(await screen.findByRole('button', { name: 'Import anyway' }))
    expect(t.calls.importMod!.at(-1)![1]).toBe('Tool')
    const mine = within(await screen.findByRole('region', { name: 'Imported mods' }))
    expect(await mine.findByText(/^\s*Tool\s*$/, { selector: '[id^=name-]' })).toBeInTheDocument()
    expect(screen.getByText('Tool imported.')).toBeInTheDocument()
  })

  test('a newer version: what it replaces, and the settings that stay', async () => {
    const files: ModLook['files'] = [
      { to: 'Tool.dll', size: 2048, change: 'replaced' },
      { to: 'Tool.ini', size: 10, change: 'kept' },
    ]
    const listed = { id: 'tool', name: 'TOOL' }
    const { drop } = await open(
      ready({
        files,
        replaces: { name: 'Tool', version: '1.0.0' },
        removed: ['old.dds'],
        stays: ['notes.txt'],
        listed,
      }),
    )
    drop()
    const box = await screen.findByRole('dialog', { name: 'Tool' })
    const under = (title: string) =>
      within(within(box).getByRole('list', { name: title }))
        .getAllByRole('listitem')
        .map((li) => li.textContent?.trim())
    expect(under('Replaced')).toEqual(['Tool.dll 2 KiB'])
    expect(under('Removed')).toEqual(['old.dds'])
    expect(under('Kept as you have them')).toEqual(['Tool.ini', 'notes.txt'])
    expect(within(box).queryByRole('list', { name: 'Added' })).toBeNull()
    expect(box).toHaveTextContent('Takes the place of the one you have (1.0.0).')
    expect(box).toHaveTextContent('TOOL is also in the launcher’s list')
  })

  test('refused: why, and nothing to say yes to', async () => {
    const { drop, user, t } = await open(refused({}))
    drop()
    const box = await screen.findByRole('alertdialog', { name: 'Nothing was imported' })
    expect(box).toHaveTextContent('tool.exe is a program to run, not a mod the game loads.')
    expect(within(box).getAllByRole('button')).toHaveLength(1)
    await user.keyboard('{Escape}')
    expect(screen.queryByRole('alertdialog')).toBeNull()
    expect(t.calls.importMod).toBeUndefined()
  })

  test('it runs on a mod of the list: one press shows that one', async () => {
    const listed = { id: 'sample-road', name: 'Sample road' }
    const { drop, user } = await open(refused({ why: 'host', file: 'SampleRoad.dll', listed }))
    drop()
    await user.click(await screen.findByRole('button', { name: 'See Sample road' }))
    const card = await screen.findByTestId('mod-card')
    await waitFor(() => expect(within(card).getByRole('heading', { name: 'Sample road' })).toBeInTheDocument())
    expect(screen.queryByRole('alertdialog')).toBeNull()
  })

  test('on another page a zip is still one of Mandy', async () => {
    const { t, user, drop } = await open()
    await user.click(screen.getByRole('tab', { name: 'Settings' }))
    drop()
    expect(await screen.findByRole('dialog', { name: /^Mandy \d/ })).toBeInTheDocument()
    expect(t.calls.lookAtMod).toBeUndefined()
  })

  test('every reason the backend can give has its sentence in every language, with the names it is about', async () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'mods', 'import.rs'), 'utf8')
    const all = /pub enum Why \{([\s\S]*?)\n\}/.exec(rust)![1]!
    const whys = [...all.matchAll(/^ {4}(\w+),$/gm)].map((m) => m[1]!.charAt(0).toLowerCase() + m[1]!.slice(1))
    expect(whys).toHaveLength(24)
    const { stores, t } = await open()
    const silent = ['several', 'nothing', 'bomb', 'mandy', 'alreadyThere']
    for (const why of whys as ModRefusal['why'][]) {
      const patch = { why, file: 'file.x', owner: 'Owner' }
      t.backend.commands.lookAtMod = async () => refused(patch)
      await stores.modImport.look(['D:\\folder'])
      const said = new Set<string>()
      for (const lang of LANGS) {
        i18n.setLang(lang)
        const text = (await screen.findByRole('alertdialog')).querySelector('p')!.textContent!
        await waitFor(() => expect(text.trim().length, `${why} ${lang}`).toBeGreaterThan(15))
        said.add(document.querySelector('#mod-import-body')!.textContent!)
        if (!silent.includes(why)) expect(text, `${why} ${lang}`).toContain('file.x')
        expect(text).not.toMatch(/[{}]/)
      }
      expect(said.size, why).toBeGreaterThan(4)
      stores.modImport.close()
    }
  })
})

describe('the mods that were imported', () => {
  test('are turned off, and removed; one put there by hand is handed to the launcher', async () => {
    const { t, user } = await open()
    const mine = () => within(screen.getByRole('region', { name: 'Imported mods' }))
    expect(mine().getByText(/1\.4 · from sample-lights\.zip · 48 KiB/)).toBeInTheDocument()
    await user.click(mine().getByRole('switch', { name: 'Sample lights on' }))
    expect(t.calls.switchMods!.at(-1)!.slice(1)).toEqual([['sample_lights/mod.json'], false])
    expect(mine().getByText(/· Off/)).toBeInTheDocument()
    await user.click(mine().getByRole('button', { name: 'Remove', description: 'Sample lights' }))
    expect(t.calls.removeMod!.at(-1)![1]).toBe('import-sample-lights')
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Imported mods' })).toBeNull())

    await user.click(screen.getByRole('button', { name: 'Hand it to the launcher', description: 'MyOwnMod.asi' }))
    expect(t.calls.adoptMod!.at(-1)![1]).toEqual(['MyOwnMod.asi'])
    expect(await screen.findByText('The launcher now looks after MyOwnMod.asi.')).toBeInTheDocument()
    expect(mine().getByText(/put there by hand/)).toBeInTheDocument()
  })

  test('one that has lost a file, or what it runs on, says so', async () => {
    const { t, stores } = await open()
    const report = stores.mods.report!
    const [lights] = report.imported
    const say = async (patch: object) => {
      t.backend.commands.modsStatus = async () => ({ ...report, imported: [{ ...lights!, ...patch }] })
      await stores.mods.refresh()
    }
    await say({ changed: ['sample_lights/main.lua'] })
    expect(await screen.findByText(/sample_lights\/main\.lua/)).toHaveClass('trouble')
    await say({ needs: ['Gone.dll'], missingNeeds: ['Gone.dll'] })
    expect(await screen.findByText('Does not work: Gone.dll is missing')).toBeInTheDocument()
    await say({ needs: ['SamplePlugin.asi'], missingNeeds: ['SamplePlugin.asi'] })
    expect(await screen.findByText('Does not work: SamplePlugin.asi is off')).toBeInTheDocument()
  })

  test('from the keyboard: both ways to bring one are in reach, and closed while the game runs', async () => {
    const { t, user } = await open()
    await user.click(screen.getByRole('button', { name: 'Import a mod' }))
    const box = await screen.findByRole('dialog', { name: 'sample' })
    await user.tab()
    expect(within(box).getByRole('button', { name: 'Import anyway' })).toHaveFocus()
    await user.tab()
    expect(within(box).getByRole('group')).toHaveFocus()
    await user.keyboard('{Escape}')
    expect(screen.getByRole('button', { name: 'Import a mod' })).toHaveFocus()
    await user.click(screen.getByRole('button', { name: 'Import a folder' }))
    expect(t.calls.lookAtMod!.at(-1)![1]).toEqual(['C:\\Example\\Picked'])
  })
})
