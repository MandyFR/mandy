import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { PrepareStatus } from '../backend/types'
import { testConfig } from './fixtures/testConfig'
import { PrepareStore } from './prepare.svelte'

function setup(prepareStatus: () => Promise<PrepareStatus>) {
  const command = vi.fn(prepareStatus)
  const config = testConfig()
  return { store: new PrepareStore({ commands: { prepareStatus: command }, config: () => config }), command, config }
}

describe('PrepareStore', () => {
  test('starts unknown', () => {
    expect(setup(() => Promise.resolve({ state: 'prepared' })).store.state).toBe('unknown')
  })

  test('refresh maps the backend’s state', async () => {
    const { store, command, config } = setup(() => Promise.resolve({ state: 'new_driver' }))
    await store.refresh()
    expect(command).toHaveBeenCalledWith(config)
    expect(store.state).toBe('new_driver')
  })

  test('a BackendError gives unknown, also after a known state', async () => {
    let fail = false
    const { store } = setup(() =>
      fail ? Promise.reject(new BackendError('prepare_status', 'no exe')) : Promise.resolve({ state: 'prepared' }),
    )
    await store.refresh()
    expect(store.state).toBe('prepared')
    fail = true
    await store.refresh()
    expect(store.state).toBe('unknown')
  })

  test('an older answer that arrives after a newer one is dropped', async () => {
    const resolvers: ((s: PrepareStatus) => void)[] = []
    const { store } = setup(() => new Promise((resolve) => resolvers.push(resolve)))
    const first = store.refresh()
    const second = store.refresh()
    resolvers[1]?.({ state: 'prepared' })
    await second
    resolvers[0]?.({ state: 'not_prepared' })
    await first
    expect(store.state).toBe('prepared')
  })
})
