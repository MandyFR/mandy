import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { FgTools } from '../backend/types'
import { testConfig } from './fixtures/testConfig'
import { FgToolsStore } from './fgtools.svelte'

const TOOLS: FgTools = {
  card: 'RTX 4070',
  mfg_unlocker: { path: 'C:/game/winmm.dll', version: '1.7.2' },
  optiscaler: null,
  lines: [{ level: 'info', text: 'found' }],
  summary: 'ok',
}

function setup(fgTools: () => Promise<FgTools | null>, leonidaExe = 'C:/game/leonida.exe') {
  const command = vi.fn(fgTools)
  const config = testConfig()
  config.paths.leonidaExe = leonidaExe
  return { store: new FgToolsStore({ commands: { fgTools: command }, config: () => config }), command, config }
}

describe('FgToolsStore', () => {
  test('starts null', () => {
    expect(setup(() => Promise.resolve(TOOLS)).store.tools).toBeNull()
  })

  test('refresh shows what the backend found', async () => {
    const { store, command, config } = setup(() => Promise.resolve(TOOLS))
    await store.refresh()
    expect(command).toHaveBeenCalledWith(config)
    expect(store.tools).toEqual(TOOLS)
  })

  test('null from the backend gives null', async () => {
    let answer: FgTools | null = TOOLS
    const { store } = setup(() => Promise.resolve(answer))
    await store.refresh()
    answer = null
    await store.refresh()
    expect(store.tools).toBeNull()
  })

  test('a rejection gives null', async () => {
    let fail = false
    const { store } = setup(() =>
      fail ? Promise.reject(new BackendError('fg_tools', 'old exe')) : Promise.resolve(TOOLS),
    )
    await store.refresh()
    fail = true
    await store.refresh()
    expect(store.tools).toBeNull()
  })

  test('without leonida.exe it asks nothing and shows nothing', async () => {
    const { store, command } = setup(() => Promise.resolve(TOOLS), '')
    await store.refresh()
    expect(command).not.toHaveBeenCalled()
    expect(store.tools).toBeNull()
  })
})
