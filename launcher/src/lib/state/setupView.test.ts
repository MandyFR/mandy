import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { beforeEach, describe, expect, test } from 'vitest'
import type { LauncherStats, Package, SetupCheck } from '../backend/types'
import { i18n, LANGS, type Lang } from '../i18n/index.svelte'
import type { RunState } from './run'
import {
  checkRows,
  fixableCount,
  groupChecks,
  setupIssues,
  setupSummary,
  setupToFix,
  type CheckRowModel,
} from './setupView'

beforeEach(() => i18n.setLang('en'))

const READY: RunState = { kind: 'ready' }

function check(patch: Partial<SetupCheck> & { id: string }): SetupCheck {
  return { title: 'A check', status: 'ok', detail: 'Fine.', admin: false, reboot: false, ...patch }
}

function pkg(id: string, status: Package['status'] = 'Verified'): Package {
  return { id, title: `Package ${id}`, detail: '', folder: id, status, missing: [], mismatched: [] }
}

type Input = Parameters<typeof checkRows>[0]

function rows(patch: Partial<Input> = {}): CheckRowModel[] {
  return checkRows({ checks: [], run: READY, prepare: 'prepared', stats: null, packages: [], ...patch })
}

function rowOf(id: string, patch: Partial<Input> = {}): CheckRowModel {
  const found = rows(patch).find((r) => r.id === id)
  if (!found) throw new Error(`no row ${id}`)
  return found
}

describe('the backend checks', () => {
  test.each([
    ['ok', 'ok'],
    ['warn', 'warn'],
    ['bad', 'bad'],
    ['info', 'rec'],
  ] as const)('status %s gives tone %s', (status, tone) => {
    expect(rowOf('c', { checks: [check({ id: 'c', status })] }).tone).toBe(tone)
  })

  test('rows come in the backend order, then shaders, then runtimes', () => {
    const list = rows({ checks: [check({ id: 'b' }), check({ id: 'a' })], packages: [pkg('p')] })
    expect(list.map((r) => r.id)).toEqual(['b', 'a', 'shaders', 'runtimes'])
  })

  test('the title is the translated id, in the language of the window', () => {
    i18n.setLang('fr')
    expect(rowOf('gpu', { checks: [check({ id: 'gpu', title: 'Graphics card' })] }).title).toBe('Carte graphique')
    i18n.setLang('de')
    expect(rowOf('gpu', { checks: [check({ id: 'gpu', title: 'Graphics card' })] }).title).toBe('Grafikkarte')
  })

  test('an id the tables do not know keeps the backend English title', () => {
    expect(rowOf('mystery', { checks: [check({ id: 'mystery', title: 'Something new' })] }).title).toBe('Something new')
  })

  test('the detail is the measured fact with its values filled in', () => {
    const c = check({
      id: 'gpu',
      measured: { text: '{gpu} · {gb} GB', vars: { gpu: 'RTX 4070', gb: '12' } },
      expected: { text: 'NVIDIA', vars: {} },
    })
    expect(rowOf('gpu', { checks: [c] }).detail).toBe('RTX 4070 · 12 GB')
  })

  test('what the check needs is the expected fact, shown when it says something else than what was measured', () => {
    const driver = check({
      id: 'driver',
      measured: { text: '{version}', vars: { version: '621.40' } },
      expected: { text: '{version} or newer', vars: { version: '572.16' } },
    })
    expect(rowOf('driver', { checks: [driver] }).expected).toBe('expected: 572.16 or newer')
    const same = check({
      id: 'remappers',
      measured: { text: 'None running', vars: {} },
      expected: { text: 'None running', vars: {} },
    })
    expect(rowOf('remappers', { checks: [same] }).expected).toBeNull()
    expect(rowOf('plain', { checks: [check({ id: 'plain' })] }).expected).toBeNull()
  })

  test('a check with no measured fact shows the backend detail', () => {
    expect(rowOf('c', { checks: [check({ id: 'c', detail: 'Could not be read.' })] }).detail).toBe('Could not be read.')
  })

  test('flags come from admin and reboot', () => {
    const c = check({ id: 'c', status: 'warn', fix: 'Do it', admin: true, reboot: true })
    expect(rowOf('c', { checks: [c] }).flags).toEqual(['admin', 'restart'])
    expect(rowOf('c', { checks: [{ ...c, reboot: false }] }).flags).toEqual(['admin'])
    expect(rowOf('c', { checks: [{ ...c, admin: false, reboot: false }] }).flags).toEqual([])
  })

  test('a check with a fix gets a fix action labelled by its translated id, else by the backend label', () => {
    const c = check({ id: 'pagefile', status: 'bad', fix: 'Set to System managed' })
    expect(rowOf('pagefile', { checks: [c] }).action).toEqual({ kind: 'fix', label: 'Set to System managed' })
    i18n.setLang('fr')
    expect(rowOf('pagefile', { checks: [c] }).action).toEqual({ kind: 'fix', label: 'Laisser Windows gérer' })
    expect(rowOf('other', { checks: [check({ id: 'other', status: 'warn', fix: 'Raw label' })] }).action).toEqual({
      kind: 'fix',
      label: 'Raw label',
    })
    expect(rowOf('none', { checks: [check({ id: 'none', status: 'warn' })] }).action).toBeNull()
  })

  test('a plain check has no progress', () => {
    expect(rowOf('c', { checks: [check({ id: 'c' })] }).progress).toBeNull()
  })
})

describe('the shaders row', () => {
  const stats = (ready: number | null): LauncherStats => ({ ready, preparedFor: null })

  test('not compiled yet: a recommendation with a compile action', () => {
    const row = rowOf('shaders', { prepare: 'not_prepared' })
    expect(row).toMatchObject({ tone: 'rec', detail: 'Not compiled yet: can take about 30 min on a mid-range card' })
    expect(row).toMatchObject({ action: { kind: 'compile' }, progress: null })
    expect(row.title).toBe('Shaders')
  })

  test('a new driver: a recommendation with a compile action', () => {
    expect(rowOf('shaders', { prepare: 'new_driver' })).toMatchObject({
      tone: 'rec',
      detail: 'The driver or Direct3D changed: recompile',
      action: { kind: 'compile' },
    })
  })

  test('prepared: ok, with the number of pipelines on record', () => {
    expect(rowOf('shaders', { prepare: 'prepared', stats: stats(94112) })).toMatchObject({
      tone: 'ok',
      detail: 'All ready (94,112)',
      action: null,
    })
    expect(rowOf('shaders', { prepare: 'prepared', stats: stats(1) }).detail).toBe('Ready (1)')
  })

  test('prepared: what the launcher remembers of the pipelines is the note of the row, not its text', () => {
    const now = Date.now()
    const known: LauncherStats = {
      ready: 500,
      lastCheckSecs: 3.5,
      lastFullPrecompileSecs: 840,
      lastStartAt: Math.floor(now / 1000) - 5 * 86400,
      lastStopAt: Math.floor(now / 1000) - 2 * 3600 - 30,
      preparedFor: null,
    }
    expect(rowOf('shaders', { prepare: 'prepared', stats: known })).toMatchObject({
      detail: 'All ready (500)',
      note: 'Pipelines checked in 4 sec · First preparation took 14 min · Last played 2 hours ago',
    })
  })

  test('the last played time falls back to the last start, and a fact the launcher does not have is left out', () => {
    const now = Date.now()
    const stats: LauncherStats = { ready: 7, lastStartAt: Math.floor(now / 1000) - 86400 - 30, preparedFor: null }
    expect(rowOf('shaders', { prepare: 'prepared', stats }).note).toBe('Last played yesterday')
    expect(rowOf('shaders', { prepare: 'prepared', stats: { ready: 7, preparedFor: null } })).not.toHaveProperty('note')
  })

  test('the facts follow the language', () => {
    i18n.setLang('fr')
    const stats: LauncherStats = { ready: 7, lastCheckSecs: 3.5, preparedFor: null }
    // The unit formats use a no-break space in French: compared as plain spaces.
    const row = rowOf('shaders', { prepare: 'prepared', stats })
    expect(row.detail).toBe('Tous prêts (7)')
    expect(row.note?.replace(/\s/g, ' ')).toBe('Pipelines vérifiés en 4 s')
  })

  // A Compile only sets the check's time too (the blob step's "kept as pipeline blobs, in N s", or "nothing to make
  // (12 ms)"): the words name no start, and a check under a second says so rather than "0 sec".
  test('the last check names no start, and one under a second says so in every language', () => {
    const quick: LauncherStats = { ready: 7, lastCheckSecs: 0.012, preparedFor: null }
    const slow: LauncherStats = { ready: 7, lastCheckSecs: 0.6, preparedFor: null }
    expect(rowOf('shaders', { prepare: 'prepared', stats: slow }).note).toBe('Pipelines checked in 1 sec')
    const said: Record<Lang, string> = {
      en: 'Pipelines checked in under a second',
      fr: 'Pipelines vérifiés en moins d’une seconde',
      de: 'Pipelines in unter einer Sekunde geprüft',
      es: 'Pipelines comprobados en menos de un segundo',
      pt: 'Pipelines verificados em menos de um segundo',
      ru: 'Пайплайны проверены меньше чем за секунду',
    }
    for (const lang of LANGS) {
      i18n.setLang(lang)
      expect(rowOf('shaders', { prepare: 'prepared', stats: quick }).note, lang).toBe(said[lang])
    }
  })

  test('prepared without a count: ok, no number invented', () => {
    const row = rowOf('shaders', { prepare: 'prepared', stats: null })
    expect(row.tone).toBe('ok')
    expect(row.detail).not.toMatch(/\d/)
    expect(row.action).toBeNull()
  })

  // Unknown (a new leonida.exe alone, an older record, an identity part not read): the next start may compile first.
  // Neutral: not OK, not to fix; Compile now offered, whatever the record's counts.
  test('unknown: neutral, says the next start may compile, and offers Compile now', () => {
    for (const record of [null, stats(500)]) {
      expect(rowOf('shaders', { prepare: 'unknown', stats: record })).toMatchObject({
        tone: 'rec',
        detail: 'New version: may compile at the next start',
        action: { kind: 'compile' },
      })
    }
    i18n.setLang('fr')
    expect(rowOf('shaders', { prepare: 'unknown', stats: null }).detail).toBe(
      'Nouvelle version\u00a0: compilation possible au prochain lancement',
    )
  })

  test('while the shaders are translated: busy with the share done', () => {
    const run: RunState = { kind: 'preparing', step: 'shaders', done: 43, total: 100, secondsLeft: null, note: null }
    expect(rowOf('shaders', { run, prepare: 'not_prepared' })).toMatchObject({
      tone: 'busy',
      detail: 'Translating · 43 / 100',
      progress: 0.43,
      action: null,
    })
  })

  test('while the pipelines are compiled: busy, with its own wording', () => {
    const run: RunState = { kind: 'preparing', step: 'pipelines', done: 1200, total: 4000, secondsLeft: 90, note: null }
    expect(rowOf('shaders', { run })).toMatchObject({
      tone: 'busy',
      detail: 'Compiling pipelines · 1,200 / 4,000',
      progress: 0.3,
    })
  })

  test('a new driver’s Compile now: its shaders phase (read back, not translated) is the start of the pipelines', () => {
    const run: RunState = { kind: 'preparing', step: 'shaders', done: 400, total: 1000, secondsLeft: null, note: null }
    expect(rowOf('shaders', { run, prepare: 'new_driver' })).toMatchObject({
      tone: 'busy',
      detail: 'Preparing…',
      progress: null,
    })
    expect(rowOf('shaders', { run, prepare: 'not_prepared' }).detail).toBe('Translating · 400 / 1,000')
  })

  test('preparing without counts yet: busy, no progress', () => {
    const run: RunState = { kind: 'preparing', step: 'shaders', done: null, total: null, secondsLeft: null, note: null }
    expect(rowOf('shaders', { run })).toMatchObject({ tone: 'busy', progress: null, action: null })
  })

  test('a step with nothing to do (0 of 0: every pipeline made before) is complete, as on PLAY', () => {
    const empty: RunState = { kind: 'preparing', step: 'pipelines', done: 0, total: 0, secondsLeft: 0, note: null }
    expect(rowOf('shaders', { run: empty })).toMatchObject({
      tone: 'busy',
      detail: 'Compiling pipelines · 0 / 0',
      progress: 1,
    })
  })

  test('the share done never goes past 1', () => {
    const run: RunState = { kind: 'preparing', step: 'shaders', done: 12, total: 10, secondsLeft: null, note: null }
    expect(rowOf('shaders', { run }).progress).toBe(1)
  })

  test('a game that is playing does not turn the row busy', () => {
    expect(rowOf('shaders', { run: { kind: 'playing' }, prepare: 'prepared', stats: stats(3) }).tone).toBe('ok')
  })
})

describe('the runtimes row', () => {
  test('every package installed: ok', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), pkg('b')] })
    expect(row).toMatchObject({ tone: 'ok', action: null, progress: null })
    expect(row.title).toBe("Mandy's components")
  })

  test('one package missing: a warning that offers to install, naming the package', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), pkg('b', 'Missing')] })
    expect(row.tone).toBe('warn')
    expect(row.detail).toContain('Package b')
    expect(row.action).toEqual({ kind: 'install-runtimes' })
  })

  test('a package whose files do not match its hash is not ok: a warning naming it, offering to reinstall it', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), pkg('b', 'Installed')] })
    expect(row.tone).toBe('warn')
    expect(row.detail).toBe('Files do not match their SHA-256: Package b')
    expect(row.action).toEqual({ kind: 'reinstall-runtimes', ids: ['b'] })
    expect(row.folders).toEqual([
      { id: 'a', name: 'Package a' },
      { id: 'b', name: 'Package b' },
    ])
  })

  test('missing and mismatched together: both are said, and both are reinstalled, in package order', () => {
    const row = rowOf('runtimes', { packages: [pkg('a', 'Installed'), pkg('b', 'Missing'), pkg('c')] })
    expect(row.detail).toBe('Not installed: Package b · Files do not match their SHA-256: Package a')
    expect(row.action).toEqual({ kind: 'reinstall-runtimes', ids: ['a', 'b'] })
  })

  test('after a failed install the files of the first package that is not verified are asked for', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), pkg('b', 'Installed')], installFailed: true })
    expect(row.action).toEqual({ kind: 'import-runtime', id: 'b' })
  })

  test('after a failed install: choose the files of the first missing package', () => {
    const row = rowOf('runtimes', { packages: [pkg('a', 'Missing'), pkg('b', 'Missing')], installFailed: true })
    expect(row.action).toEqual({ kind: 'import-runtime', id: 'a' })
  })

  test('a failed install that left nothing missing is no longer a failure', () => {
    expect(rowOf('runtimes', { packages: [pkg('a')], installFailed: true }).action).toBeNull()
  })

  test('while a package installs: busy, with the backend message and the share of bytes done', () => {
    const runtimeProgress = { id: 'a', message: 'Installing a…', bytes: 50, total: 200 }
    expect(rowOf('runtimes', { packages: [pkg('a', 'Missing')], runtimeProgress })).toMatchObject({
      tone: 'busy',
      detail: 'Installing a…',
      progress: 0.25,
      action: null,
    })
    const unknownSize = { ...runtimeProgress, total: null }
    expect(rowOf('runtimes', { packages: [pkg('a', 'Missing')], runtimeProgress: unknownSize }).progress).toBeNull()
  })

  test('the runtimes row names the packages that are on disk, for their folder buttons', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), pkg('b', 'Missing'), pkg('c', 'Installed')] })
    expect(row.folders).toEqual([
      { id: 'a', name: 'Package a' },
      { id: 'c', name: 'Package c' },
    ])
    expect(rowOf('runtimes', { packages: [pkg('b', 'Missing')] }).folders).toEqual([])
    expect(rowOf('shaders').folders).toBeUndefined()
    expect(rowOf('c', { checks: [check({ id: 'c' })] }).folders).toBeUndefined()
  })

  test('no package read yet: no row', () => {
    expect(rows({ packages: [] }).map((r) => r.id)).not.toContain('runtimes')
  })
})

describe('the runtimes row and the card (packages this card does not use are listed, not counted)', () => {
  const rtx4070 = { gpu: 'NVIDIA GeForce RTX 4070' }
  const amd = { gpu: 'AMD Radeon RX 7900 XTX' }

  test('RTX 4070: a missing MFG Unlocker is not a problem, and the row says it is not used on this card', () => {
    const row = rowOf('runtimes', { packages: [pkg('dlss'), pkg('mfg', 'Missing')], hardware: rtx4070 })
    expect(row).toMatchObject({ tone: 'ok', action: null })
    expect(row.detail).toBe('All installed · Not used on this card: Package mfg')
  })

  test('AMD: a missing DLSS is not a problem; a missing SDL is, and Install fetches that one only', () => {
    const packages = [pkg('dlss', 'Missing'), pkg('sdl', 'Missing'), pkg('fsr')]
    const row = rowOf('runtimes', { packages, hardware: amd })
    expect(row.tone).toBe('warn')
    expect(row.detail).toBe('Not installed: Package sdl · Not used on this card: Package dlss')
    expect(row.action).toEqual({ kind: 'reinstall-runtimes', ids: ['sdl'] })
  })

  test('AMD: only NVIDIA packages missing counts nothing (badge and PLAY line)', () => {
    const input = { checks: [], run: READY, prepare: 'prepared' as const, stats: null, hardware: amd }
    expect(setupToFix({ ...input, packages: [pkg('dlss', 'Missing'), pkg('streamline', 'Installed')] })).toBe(0)
    expect(setupToFix({ ...input, hardware: rtx4070, packages: [pkg('dlss', 'Missing')] })).toBe(1)
  })

  test('a package not used on this card but verified is not mentioned', () => {
    expect(rowOf('runtimes', { packages: [pkg('dlss'), pkg('sdl')], hardware: amd }).detail).toBe('All installed')
  })
})

describe('setupSummary', () => {
  const model = (tone: CheckRowModel['tone']): CheckRowModel => ({
    id: tone,
    tone,
    title: '',
    detail: '',
    expected: null,
    flags: [],
    progress: null,
    action: null,
  })

  test('warn and bad are to fix; ok and rec are fine; a busy row is neither (it is still at work)', () => {
    const list = ['ok', 'ok', 'warn', 'bad', 'rec', 'busy'].map((tone) => model(tone as CheckRowModel['tone']))
    expect(setupSummary(list)).toEqual({ ok: 3, total: 6, toFix: 2, toDo: 0 })
  })

  test('nothing to fix', () => {
    expect(setupSummary([model('ok'), model('rec')])).toEqual({ ok: 2, total: 2, toFix: 0, toDo: 0 })
    expect(setupSummary([])).toEqual({ ok: 0, total: 0, toFix: 0, toDo: 0 })
  })

  // The Shaders row alone (no check, no package): what each state of the pipelines counts as.
  describe('the Shaders row: a compile the player should run is to do, never OK', () => {
    const summaryOf = (patch: Partial<Input>) => setupSummary(rows(patch))

    test.each([
      ['not_prepared', { ok: 0, total: 1, toFix: 0, toDo: 1 }],
      ['new_driver', { ok: 0, total: 1, toFix: 0, toDo: 1 }],
      ['unknown', { ok: 0, total: 1, toFix: 0, toDo: 1 }],
      ['prepared', { ok: 1, total: 1, toFix: 0, toDo: 0 }],
    ] as const)('%s', (prepare, expected) => {
      expect(summaryOf({ prepare })).toEqual(expected)
    })

    test('compiling (busy): neither OK nor to do, it is at work', () => {
      const run: RunState = { kind: 'preparing', step: 'pipelines', done: 5, total: 10, secondsLeft: 3, note: null }
      expect(summaryOf({ run, prepare: 'not_prepared' })).toEqual({ ok: 0, total: 1, toFix: 0, toDo: 0 })
    })

    test('a compile to do is not a problem: the badge and PLAY do not count it', () => {
      expect(setupToFix({ checks: [], run: READY, prepare: 'not_prepared', stats: null, packages: [] })).toBe(0)
      expect(setupToFix({ checks: [], run: READY, prepare: 'unknown', stats: null, packages: [] })).toBe(0)
    })
  })

  test('the count agrees with the store problem count over the same checks', () => {
    const checks = [
      check({ id: 'a', status: 'warn' }),
      check({ id: 'b', status: 'bad' }),
      check({ id: 'c', status: 'info' }),
      check({ id: 'd' }),
    ]
    const list = rows({ checks }).filter((r) => checks.some((c) => c.id === r.id))
    expect(setupSummary(list).toFix).toBe(checks.filter((c) => c.status === 'warn' || c.status === 'bad').length)
  })
})

describe('fixableCount', () => {
  test('counts the warn and bad rows that have a fix to apply, without the links', () => {
    const checks = [
      check({ id: 'pagefile', status: 'bad', fix: 'Set' }),
      check({ id: 'hags', status: 'warn', fix: 'Turn on' }),
      check({ id: 'remappers', status: 'warn' }),
      check({ id: 'gpu', status: 'warn', fix: 'Open Mandy releases' }),
      check({ id: 'driver', status: 'warn', fix: 'Get the latest driver' }),
    ]
    expect(fixableCount(rows({ checks }))).toBe(2)
  })
})

describe('a fix under way that says what it does (Proton, on Linux)', () => {
  const runner = check({ id: 'runner', status: 'warn', fix: 'Set up now', measured: { text: 'Not found', vars: {} } })
  const mb = 1024 ** 2

  test('its row is at work: how much is downloaded, the bar and Stop', () => {
    const fixProgress = { id: 'runner', message: 'Downloading GE-Proton11-19 (25%)', bytes: 150 * mb, total: 600 * mb }
    const row = rowOf('runner', { checks: [runner, check({ id: 'swap', status: 'bad', fix: 'x' })], fixProgress })
    expect(row).toMatchObject({ tone: 'busy', detail: 'Downloading · 150 of 600 MB', expected: null, progress: 0.25 })
    expect(row.action).toEqual({ kind: 'stop-fix' })
    const all = rows({ checks: [runner, check({ id: 'swap', status: 'bad', fix: 'x' })], fixProgress })
    expect(all.find((r) => r.id === 'swap')?.tone).toBe('bad')
    expect(groupChecks(all).now.map((r) => r.id)).toEqual(['runner', 'swap'])
    expect(setupSummary(all).toFix).toBe(1)
    expect(fixableCount(all)).toBe(1)
  })

  test('a step without a size (unpacking, the prefix) has no bar, in the language of the window', () => {
    i18n.setLang('fr')
    const fixProgress = { id: 'runner', message: 'Unpacking GE-Proton11-19', bytes: 0, total: null }
    const row = rowOf('runner', { checks: [runner], fixProgress })
    expect(row).toMatchObject({ detail: 'Préparation de Proton…', progress: null, action: { kind: 'stop-fix' } })
  })
})

describe('setupIssues (the badge and PLAY read the same rows)', () => {
  const stores = (patch: { checks?: SetupCheck[]; packages?: Package[]; installing?: boolean; gpu?: string } = {}) => ({
    setup: { checks: patch.checks ?? [], fixProgress: null },
    hardware: { current: patch.gpu ? { gpu: patch.gpu, vramBytes: null, logicalCores: 8, os: 'W' } : null },
    run: { state: READY },
    prepare: { state: 'not_prepared' as const },
    stats: { current: null },
    runtimes: {
      packages: patch.packages ?? [],
      progress: patch.installing ? { id: 'p', message: 'Installing p…', bytes: 0, total: null } : null,
    },
  })

  test('the warn and bad rows in page order, a missing runtime package included; rec rows are not problems', () => {
    const checks = [
      check({ id: 'a', title: 'Page file', status: 'bad' }),
      check({ id: 'b', title: 'Driver', status: 'info' }),
      check({ id: 'c', title: 'Video memory', status: 'warn' }),
    ]
    const issues = setupIssues(stores({ checks, packages: [pkg('p', 'Missing')] }))
    expect(issues.map((r) => r.title)).toEqual(['Page file', 'Video memory', "Mandy's components"])
  })

  test('the card decides which packages count: a missing DLSS on an AMD card is not a problem', () => {
    expect(setupIssues(stores({ packages: [pkg('dlss', 'Missing')], gpu: 'AMD Radeon RX 7900 XTX' }))).toEqual([])
    expect(setupIssues(stores({ packages: [pkg('dlss', 'Missing')], gpu: 'NVIDIA GeForce RTX 4070' }))).toHaveLength(1)
  })

  test('a runtime install at work is not a problem', () => {
    expect(setupIssues(stores({ packages: [pkg('p', 'Missing')], installing: true }))).toEqual([])
  })

  test('its length is setupToFix of the same values', () => {
    const checks = [check({ id: 'a', status: 'warn' })]
    const input = { checks, run: READY, prepare: 'not_prepared' as const, stats: null, packages: [pkg('p', 'Missing')] }
    expect(setupIssues(stores({ checks, packages: [pkg('p', 'Missing')] }))).toHaveLength(setupToFix(input))
  })
})

describe('setupToFix', () => {
  test('is the summary count of the same inputs: runtime packages count, rec rows do not', () => {
    const checks = [check({ id: 'a', status: 'warn' }), check({ id: 'b', status: 'info' })]
    const input = { checks, run: READY, prepare: 'not_prepared' as const, stats: null, packages: [pkg('p', 'Missing')] }
    expect(setupToFix(input)).toBe(2)
    expect(setupToFix(input)).toBe(setupSummary(checkRows(input)).toFix)
    expect(setupToFix({ ...input, packages: [pkg('p')] })).toBe(1)
    expect(setupToFix({ ...input, packages: [pkg('p', 'Installed')] })).toBe(2)
  })
})

describe('a runtime package installed on request (Intel XeSS)', () => {
  const xess = (status: Package['status']): Package => ({ ...pkg('xess', status), onRequest: true })

  test('missing, it is neither counted nor named, and the row stays ready', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), xess('Missing')] })
    expect(row.tone).toBe('ok')
    expect(row.detail).not.toContain('Package xess')
    expect(rows({ packages: [xess('Missing')] }).map((r) => r.id)).not.toContain('runtimes')
  })

  test('on disk with other files, it is checked like the others', () => {
    const row = rowOf('runtimes', { packages: [pkg('a'), xess('Installed')] })
    expect(row.tone).toBe('warn')
    expect(row.action).toEqual({ kind: 'reinstall-runtimes', ids: ['xess'] })
  })
})

describe('groupChecks', () => {
  const ids = (rows: { id: string }[]): string[] => rows.map((row) => row.id)

  test('what is to do comes first whatever it is about, the rest by topic', () => {
    const rows = checkRows({
      checks: [
        check({ id: 'gpu' }),
        check({ id: 'driver', status: 'info' }),
        check({ id: 'pagefile', status: 'bad', fix: 'Fix' }),
        check({ id: 'hags' }),
        check({ id: 'gamefiles' }),
      ],
      run: { kind: 'ready' },
      prepare: 'not_prepared',
      stats: null,
      packages: [],
    })
    const { now, fine } = groupChecks(rows)
    expect(ids(now)).toEqual(['pagefile', 'shaders'])
    expect(fine.map(({ topic, rows: items }) => [topic, ids(items)])).toEqual([
      ['card', ['gpu', 'driver']],
      ['windows', ['hags']],
      ['game', ['gamefiles']],
    ])
  })

  test('every check pcsetup.rs makes has a topic of its own choosing, or is about the game', () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'pcsetup.rs'), 'utf8')
    const made = new Set([...rust.matchAll(/Check::new\(\s*"(\w+)"/g)].map((m) => m[1]!))
    expect(made.size).toBeGreaterThan(8)
    const about = (id: string): string => groupChecks([rowOf(id, { checks: [check({ id })] })]).fine[0]!.topic
    const game = [...made].filter((id) => about(id) === 'game')
    expect(game.sort()).toEqual(['drive', 'gamefiles', 'preset'])
  })
})
