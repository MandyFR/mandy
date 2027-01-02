import { beforeEach, describe, expect, test, vi } from 'vitest'
import type { ModAnswer, ModLook, ModRefusal } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { testConfig } from './fixtures/testConfig'
import { ModImportStore, type ModImportDeps } from './modImport.svelte'

const PATH = 'D:\\mods\\Tool.zip'
const look: ModLook = {
  name: 'Tool',
  version: '1.0.0',
  from: 'Tool.zip',
  folder: 'C:/game/mods',
  files: [{ to: 'Tool.dll', size: 10, change: 'new' }],
  left: [],
  replaces: null,
  removed: [],
  stays: [],
  listed: null,
  digest: 'abc',
}
const refusal = (patch: Partial<ModRefusal>): ModAnswer => ({
  kind: 'refused',
  refusal: { why: 'nothing', file: 'Tool.zip', owner: null, listed: null, ...patch },
})

function setup(answer: ModAnswer = { kind: 'ready', look }, blocked: ModImportDeps['mods']['blocked'] = null) {
  const lookAtMod = vi.fn(async () => answer)
  const mods = { blocked, import: vi.fn(async () => true) }
  const dialogs = { pickFiles: vi.fn(async () => [PATH]), pickFolder: vi.fn(async (): Promise<string | null> => null) }
  const [mandy, notify] = [vi.fn(), vi.fn()]
  const store = new ModImportStore({
    commands: { lookAtMod },
    dialogs,
    config: () => testConfig(),
    mods,
    mandy,
    notify,
  })
  return { store, lookAtMod, mods, dialogs, mandy, notify }
}

/** Told when the file is no longer needed, after any answer. */
test('whoever gave the file hears when it is done with', async () => {
  for (const answer of ['no', 'yes'] as const) {
    const done = vi.fn()
    const s = setup()
    await s.store.look(['C:/a.zip'], done)
    expect(done).not.toHaveBeenCalled()
    if (answer === 'no') s.store.close()
    else await s.store.import()
    expect(done, answer).toHaveBeenCalledOnce()
  }
})

beforeEach(() => i18n.setLang('en'))

describe('a mod brought from elsewhere', () => {
  test('dropped, it is looked at, and goes in only once the player says so', async () => {
    const s = setup()
    s.store.drag({ kind: 'over' })
    expect(s.store.state).toEqual({ kind: 'over' })
    s.store.drag({ kind: 'leave' })
    expect(s.store.state).toEqual({ kind: 'idle' })
    s.store.drag({ kind: 'drop', paths: [PATH] })
    expect(s.store.state).toEqual({ kind: 'looking' })
    await vi.waitFor(() => expect(s.store.state).toEqual({ kind: 'asked', look }))
    expect(s.lookAtMod).toHaveBeenCalledWith(testConfig().paths.leonidaExe, [PATH])
    expect(s.mods.import).not.toHaveBeenCalled()
    // Another one dropped meanwhile does not take the question's place.
    s.store.drag({ kind: 'drop', paths: ['D:\\other.zip'] })
    expect(s.lookAtMod).toHaveBeenCalledOnce()

    await s.store.import()
    expect(s.mods.import).toHaveBeenCalledExactlyOnceWith('Tool', 'abc')
    expect(s.store.state).toEqual({ kind: 'idle' })
  })

  test('the answer is no: nothing goes in', async () => {
    const s = setup()
    await s.store.look([PATH])
    s.store.close()
    await s.store.import()
    expect(s.mods.import).not.toHaveBeenCalled()
  })

  test('picked as files or as a folder; nothing picked, nothing happens', async () => {
    const s = setup()
    await s.store.pickFolder()
    expect(s.store.state).toEqual({ kind: 'idle' })
    await s.store.pickFiles()
    expect(s.lookAtMod).toHaveBeenCalledExactlyOnceWith(testConfig().paths.leonidaExe, [PATH])
  })

  test.each([
    ['running', 'Close the game to install or remove mods.'],
    ['busy', 'Something else is being installed. Try again in a moment.'],
    ['no-exe', 'Choose leonida.exe in Settings first'],
  ] as const)('%s: said at once, and nothing is read', async (blocked, title) => {
    const s = setup(undefined, blocked)
    s.store.drag({ kind: 'drop', paths: [PATH] })
    await s.store.pickFiles()
    expect(s.dialogs.pickFiles).not.toHaveBeenCalled()
    expect(s.lookAtMod).not.toHaveBeenCalled()
    expect(s.notify).toHaveBeenCalledTimes(2)
    expect(s.notify.mock.lastCall![0].title).toContain(title)
  })

  test('a game started while the question waits: the yes does nothing, and says why', async () => {
    const s = setup()
    await s.store.look([PATH])
    s.mods.blocked = 'running'
    await s.store.import()
    expect(s.mods.import).not.toHaveBeenCalled()
    expect(s.notify).toHaveBeenCalledOnce()
    expect(s.store.state.kind).toBe('asked')
  })

  test('refused: the mod it runs on can be seen in the list', async () => {
    const listed = { id: 'hook', name: 'Hook' }
    const s = setup(refusal({ why: 'host', file: 'Hook.dll', listed }))
    await s.store.look([PATH])
    expect(s.store.state.kind).toBe('refused')
    s.store.see(listed)
    expect(s.store.state).toEqual({ kind: 'idle' })
    expect(s.store.wanted).toBe('hook')
    s.store.seen()
    expect(s.store.wanted).toBeNull()
  })

  test('a zip of Mandy goes to the update; its folder does not', async () => {
    const s = setup(refusal({ why: 'mandy' }))
    await s.store.look(['D:\\mandy-win64.zip'])
    expect(s.mandy).toHaveBeenCalledExactlyOnceWith(['D:\\mandy-win64.zip'])
    expect(s.store.state).toEqual({ kind: 'idle' })
    await s.store.look(['D:\\Mandy'])
    expect(s.mandy).toHaveBeenCalledOnce()
    expect(s.store.state.kind).toBe('refused')
  })

  test('a file that cannot be read at all is said, and the next one can be given', async () => {
    const s = setup()
    s.lookAtMod.mockRejectedValueOnce(new Error('Opening D:/mods/Tool.zip: denied'))
    await s.store.look([PATH])
    expect(s.notify.mock.lastCall![0]).toMatchObject({ tone: 'error', title: 'Nothing was imported' })
    await s.store.look([PATH])
    expect(s.store.state.kind).toBe('asked')
  })
})
