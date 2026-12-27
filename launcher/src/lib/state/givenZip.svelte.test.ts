import { describe, expect, test, vi } from 'vitest'
import type { GivenZip } from '../backend/types'
import { testConfig } from './fixtures/testConfig'
import { GivenZipStore, type GivenZipDeps } from './givenZip.svelte'

const PATH = 'D:\\usb\\mandy-win64.zip'
const zip = (patch: Partial<GivenZip> = {}): GivenZip => ({
  path: PATH,
  version: '2.2.1',
  currentVersion: '2.2.0',
  origin: 'official',
  older: false,
  ...patch,
})

function setup(patch: Partial<GivenZip> = {}, deps: Partial<GivenZipDeps> = {}) {
  const commands = {
    lookAtZip: vi.fn(async () => zip(patch)),
    installZip: vi.fn(async (): Promise<string | null> => null),
    olderVersions: vi.fn(async () => [{ version: '2.1.0', date: '2026-12-17' }]),
    fetchOlder: vi.fn(async (version: string) => zip({ version, older: true })),
  }
  const notify = vi.fn()
  const installed = vi.fn(async () => {})
  const store = new GivenZipStore({
    commands,
    dialogs: { pickFiles: async () => [PATH] },
    events: { onUpdateProgress: async () => () => {} },
    config: () => testConfig(),
    waits: () => null,
    installed,
    notify,
    ...deps,
  })
  return { store, commands, notify, installed }
}

describe('a Mandy zip given by hand', () => {
  test('dropped, it is looked at, and goes in only once the player says so', async () => {
    const { store, commands } = setup()
    store.drag({ kind: 'over' })
    expect(store.state).toEqual({ kind: 'over' })
    store.drag({ kind: 'leave' })
    expect(store.state).toEqual({ kind: 'idle' })
    store.drag({ kind: 'drop', paths: [PATH] })
    expect(store.state).toEqual({ kind: 'looking' })
    await vi.waitFor(() => expect(store.state).toEqual({ kind: 'asked', zip: zip() }))
    expect(commands.installZip).not.toHaveBeenCalled()
    await store.install()
    expect(commands.installZip).toHaveBeenCalledWith(PATH, testConfig().paths.leonidaExe)
    // The launcher restarts from here.
    expect(store.state.kind).toBe('installing')
  })

  test('where the launcher goes on (Linux), it is told the leonida.exe that is there, and its window is free again', async () => {
    const { store, commands, installed } = setup()
    commands.installZip.mockResolvedValue('/games/mandy/leonida.exe')
    await store.look([PATH])
    await store.install()
    expect(installed).toHaveBeenCalledExactlyOnceWith('/games/mandy/leonida.exe', '2.2.1')
    expect(store.state).toEqual({ kind: 'idle' })
  })

  test('picked in SETTINGS, it is the same; closed, nothing is installed', async () => {
    const { store, commands } = setup({ origin: 'unknown', older: true })
    await store.pick()
    expect(store.state).toMatchObject({ kind: 'asked', zip: { origin: 'unknown', older: true } })
    store.close()
    await store.install()
    expect(commands.installZip).not.toHaveBeenCalled()
  })

  test('an older version is downloaded, and goes in only once the player says so', async () => {
    let why: string | null = 'Stop the game first'
    const { store, commands, notify } = setup({}, { waits: () => why })
    await store.goBack('2.1.0')
    expect(commands.fetchOlder).not.toHaveBeenCalled()
    why = null
    const asked = store.goBack('2.1.0')
    expect(store.state).toEqual({ kind: 'fetching', version: '2.1.0', bytes: 0, total: null })
    await store.goBack('2.1.0')
    await asked
    expect(commands.fetchOlder).toHaveBeenCalledOnce()
    expect(store.state).toMatchObject({ kind: 'asked', zip: { version: '2.1.0', older: true } })
    expect(commands.installZip).not.toHaveBeenCalled()
    await store.install()
    expect(commands.installZip).toHaveBeenCalledOnce()
    const silent = setup()
    silent.commands.fetchOlder.mockRejectedValue('nobody answers')
    await silent.store.goBack('2.1.0')
    expect(silent.store.state).toEqual({ kind: 'idle' })
    expect(silent.notify).toHaveBeenCalledWith(expect.objectContaining({ tone: 'error' }))
    expect(notify).toHaveBeenCalledOnce()
  })

  test('the older versions are looked for, shown, and closed', async () => {
    const { store, commands, notify } = setup()
    expect(store.older).toBeUndefined()
    const shown = store.offerOlder()
    expect(store.older).toBeNull()
    await shown
    expect(store.older).toEqual([{ version: '2.1.0', date: '2026-12-17' }])
    store.closeOlder()
    // Closed while it looks: it stays closed.
    const late = store.offerOlder()
    store.closeOlder()
    await late
    expect(store.older).toBeUndefined()
    commands.olderVersions.mockRejectedValue('nobody answers')
    await store.offerOlder()
    expect(store.older).toEqual([])
    expect(notify).not.toHaveBeenCalled()
  })

  test('a file that is not the official one of its version cannot be installed', async () => {
    const { store, commands } = setup({ origin: 'another' })
    await store.pick()
    await store.install()
    expect(commands.installZip).not.toHaveBeenCalled()
  })

  test('nothing is looked at nor installed while a game runs', async () => {
    let why: string | null = 'Stop the game first'
    const { store, commands, notify } = setup({}, { waits: () => why })
    await store.look([PATH])
    expect(commands.lookAtZip).not.toHaveBeenCalled()
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ tone: 'warn', title: why }))
    why = null
    await store.look([PATH])
    // Started meanwhile.
    why = 'Stop the game first'
    await store.install()
    expect(commands.installZip).not.toHaveBeenCalled()
    expect(store.state.kind).toBe('asked')
  })

  test('another file, or several, is said not to be a Mandy zip', async () => {
    const { store, commands, notify } = setup()
    for (const paths of [['D:\\photo.png'], [PATH, PATH]]) await store.look(paths)
    expect(commands.lookAtZip).not.toHaveBeenCalled()
    expect(notify).toHaveBeenCalledTimes(2)
    expect(notify.mock.lastCall![0]).toMatchObject({ tone: 'error', body: 'It is not a Mandy zip (mandy-win64.zip).' })
  })

  test('what the backend refuses is said in words', async () => {
    const refused = { lookAtZip: async () => Promise.reject('[not-mandy] a.zip: it has no leonida.exe') }
    const { store, notify } = setup(
      {},
      { commands: { ...refused, installZip: vi.fn(), olderVersions: vi.fn(), fetchOlder: vi.fn() } },
    )
    await store.pick()
    expect(store.state).toEqual({ kind: 'idle' })
    expect(notify.mock.lastCall![0]).toMatchObject({ body: 'It is not a Mandy zip (mandy-win64.zip).' })
  })
})
