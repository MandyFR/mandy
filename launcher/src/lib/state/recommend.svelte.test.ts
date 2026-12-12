import { describe, expect, test, vi } from 'vitest'
import { BackendError } from '../backend/commands'
import type { Commands } from '../backend/commands'
import type { RecommendLine, RecommendReport } from '../backend/types'
import { testBoot, testConfig } from './fixtures/testConfig'
import { RecommendStore } from './recommend.svelte'
import { SettingsStore } from './settings.svelte'

function line(patch: Partial<RecommendLine> & { key: string }): RecommendLine {
  return { launcher_option: null, current: 'a', proposed: 'b', change: true, reason: '', ...patch }
}

function report(settings: RecommendLine[], patch: Partial<RecommendReport> = {}): RecommendReport {
  return {
    new_install: true,
    answer: null,
    settings,
    changes: settings.filter((s) => s.change).length,
    hardware: { summary: 'RTX 3060 · 12 GB' },
    ...patch,
  }
}

const REPORT = report([
  line({ key: 'console', launcher_option: 'console', proposed: 'series-s' }),
  line({ key: 'stream_budget', launcher_option: 'stream_budget', proposed: '4096' }),
  line({ key: 'card_budget', launcher_option: 'card_budget', proposed: 'auto', change: true }),
  line({ key: 'texture_detail', launcher_option: null, proposed: 'default' }),
])

function setup(
  recommend: Commands['recommend'],
  paths: { exe?: string; game?: string } = {},
  runActive: () => boolean = () => false,
) {
  const config = testConfig()
  if (paths.exe !== undefined) config.paths.leonidaExe = paths.exe
  if (paths.game !== undefined) config.paths.gameDir = paths.game
  const command = vi.fn(recommend)
  const settings = new SettingsStore(
    {
      commands: {
        saveConfig: vi.fn(() => Promise.resolve()),
        loadSettings: vi.fn(),
        saveSettings: vi.fn(),
        checkPath: vi.fn(),
      },
    },
    testBoot(config),
  )
  const store = new RecommendStore({
    commands: { recommend: command },
    config: () => settings.config,
    settings,
    runActive,
  })
  return { store, command, settings }
}

describe('RecommendStore.refresh', () => {
  test('shows the report the backend reads', async () => {
    const { store, command, settings } = setup(() => Promise.resolve(REPORT))
    await store.refresh()
    expect(command).toHaveBeenCalledWith(settings.config, 'read')
    expect(store.report).toEqual(REPORT)
  })

  test('null hides it', async () => {
    let answer: RecommendReport | null = REPORT
    const { store } = setup(() => Promise.resolve(answer))
    await store.refresh()
    answer = null
    await store.refresh()
    expect(store.report).toBeNull()
  })

  test('a rejection hides it', async () => {
    let fail = false
    const { store } = setup(() =>
      fail ? Promise.reject(new BackendError('recommend', 'old exe')) : Promise.resolve(REPORT),
    )
    await store.refresh()
    fail = true
    await store.refresh()
    expect(store.report).toBeNull()
  })

  test('without leonida.exe or the game folder it asks nothing', async () => {
    const noExe = setup(() => Promise.resolve(REPORT), { exe: '' })
    await noExe.store.refresh()
    expect(noExe.command).not.toHaveBeenCalled()
    const noGame = setup(() => Promise.resolve(REPORT), { game: '' })
    await noGame.store.refresh()
    expect(noGame.command).not.toHaveBeenCalled()
    expect(noGame.store.report).toBeNull()
  })
})

describe('RecommendStore.apply', () => {
  test('applies on the backend, then sets the launcher options the report names', async () => {
    const answered = report(REPORT.settings, { answer: 'apply' })
    const { store, command, settings } = setup((_config, action) =>
      Promise.resolve(action === 'read' ? REPORT : answered),
    )
    await store.refresh()
    await store.apply()
    expect(command.mock.calls.map((c) => c[1])).toEqual(['read', 'apply'])
    expect(settings.config.launch.console).toBe('series-s')
    expect(settings.config.launch.streamBudget).toBe(4096)
    // "auto" is not a number: the budget goes back to the game's own default.
    expect(settings.config.launch.cardBudget).toBeNull()
    expect(store.report).toEqual(answered)
    expect(store.error).toBeNull()
    expect(store.busy).toBe(false)
  })

  test('lines that do not change are left alone', async () => {
    const unchanged = report([
      line({ key: 'console', launcher_option: 'console', proposed: 'series-s', change: false }),
    ])
    const { store, settings } = setup(() => Promise.resolve(unchanged))
    await store.refresh()
    await store.apply()
    expect(settings.config.launch.console).toBe('series-x')
  })

  test('a rejection keeps the report, sets Rust’s message and leaves the options alone', async () => {
    const { store, settings } = setup((_config, action) =>
      action === 'apply'
        ? Promise.reject(new BackendError('recommend', 'settings.ini is locked'))
        : Promise.resolve(REPORT),
    )
    await store.refresh()
    await store.apply()
    expect(store.report).toEqual(REPORT)
    expect(store.error).toBe('settings.ini is locked')
    expect(settings.config.launch.console).toBe('series-x')
    expect(store.busy).toBe(false)
  })

  test('a new attempt clears the old error', async () => {
    let fail = true
    const { store } = setup((_config, action) =>
      action === 'apply'
        ? fail
          ? Promise.reject(new Error('locked'))
          : Promise.resolve(null)
        : Promise.resolve(REPORT),
    )
    await store.refresh()
    await store.apply()
    fail = false
    await store.apply()
    expect(store.error).toBeNull()
  })

  test('does nothing without a report or while busy', async () => {
    const empty = setup(() => Promise.resolve(null))
    await empty.store.apply()
    expect(empty.command).not.toHaveBeenCalled()

    let finish: (r: RecommendReport | null) => void = () => undefined
    const { store, command } = setup((_config, action) =>
      action === 'read' ? Promise.resolve(REPORT) : new Promise((resolve) => (finish = resolve)),
    )
    await store.refresh()
    const first = store.apply()
    expect(store.busy).toBe(true)
    await store.apply()
    expect(command.mock.calls.filter((c) => c[1] === 'apply')).toHaveLength(1)
    finish(null)
    await first
  })
})

describe('RecommendStore.decline', () => {
  test('tells the backend and hides the report', async () => {
    const { store, command, settings } = setup((_config, action) =>
      Promise.resolve(action === 'decline' ? report(REPORT.settings, { answer: 'decline' }) : REPORT),
    )
    await store.refresh()
    await store.decline()
    expect(command).toHaveBeenLastCalledWith(settings.config, 'decline')
    expect(store.report).toBeNull()
    expect(settings.config.launch.console).toBe('series-x')
  })

  test('a rejection keeps the report and sets the message', async () => {
    const { store } = setup((_config, action) =>
      action === 'decline' ? Promise.reject(new BackendError('recommend', 'locked')) : Promise.resolve(REPORT),
    )
    await store.refresh()
    await store.decline()
    expect(store.report).toEqual(REPORT)
    expect(store.error).toBe('locked')
  })
})

describe('RecommendStore: a failed answer reads the report again', () => {
  // An answer stopped at the limit may have written part of settings.ini: the card shows what the file holds now.
  test.each(['apply', 'decline'] as const)(
    'a rejected %s is followed by a read whose report is shown',
    async (action) => {
      const partly = report([line({ key: 'texture_detail', proposed: 'default' })], { changes: 1 })
      let reads = 0
      const { store, command } = setup((_config, asked) => {
        if (asked === 'read') return Promise.resolve(++reads === 1 ? REPORT : partly)
        return Promise.reject(
          new BackendError('recommend', `leonida.exe recommend --${asked} did not answer within 20 s`),
        )
      })
      await store.refresh()
      await (action === 'apply' ? store.apply() : store.decline())
      expect(command.mock.calls.map((c) => c[1])).toEqual(['read', action, 'read'])
      expect(store.report).toEqual(partly)
      expect(store.error).toBe(`leonida.exe recommend --${action} did not answer within 20 s`)
      expect(store.busy).toBe(false)
    },
  )
})

describe('RecommendStore while a run is active', () => {
  // A running game writes settings.ini back when it quits: an answer waits for the run to end (or to start).
  test('apply and decline do nothing while a run is active or starting, and go through once it ended', async () => {
    let active = true
    const { store, command } = setup(
      () => Promise.resolve(REPORT),
      {},
      () => active,
    )
    await store.refresh()
    await store.apply()
    await store.decline()
    expect(command.mock.calls.map((c) => c[1])).toEqual(['read'])
    expect(store.busy).toBe(false)
    expect(store.report).toEqual(REPORT)
    active = false
    await store.decline()
    expect(command.mock.calls.map((c) => c[1])).toEqual(['read', 'decline'])
  })
})

describe('RecommendStore: a read that answers after an apply or a decline', () => {
  function withLateRead(answers: { apply?: RecommendReport | null }) {
    let finishRead: (r: RecommendReport | null) => void = () => undefined
    let reads = 0
    const made = setup((_config, action) => {
      if (action === 'read') {
        reads++
        if (reads === 1) return Promise.resolve(REPORT)
        return new Promise<RecommendReport | null>((resolve) => (finishRead = resolve))
      }
      if (action === 'apply') return Promise.resolve(answers.apply ?? null)
      return Promise.resolve(report(REPORT.settings, { answer: 'decline' }))
    })
    return { ...made, finishRead: (r: RecommendReport | null) => finishRead(r) }
  }

  test('a declined report does not come back from a read started before the decline', async () => {
    const { store, finishRead } = withLateRead({})
    await store.refresh()
    const late = store.refresh()
    await store.decline()
    expect(store.report).toBeNull()
    finishRead(REPORT)
    await late
    expect(store.report).toBeNull()
  })

  test('an applied report is not replaced by a read started before the apply', async () => {
    const applied = report(REPORT.settings, { answer: 'apply', changes: 0 })
    const { store, finishRead } = withLateRead({ apply: applied })
    await store.refresh()
    const late = store.refresh()
    await store.apply()
    expect(store.report).toEqual(applied)
    finishRead(REPORT)
    await late
    expect(store.report).toEqual(applied)
  })
})
