// What the PC SETUP page shows: one row per PC check the backend sent (in its order), then the launcher's own two rows
// (the shaders and the runtime packages). Pure: the page reads the stores and hands their values in.

import type { Hardware, LauncherStats, Package, PrepareState, RuntimeProgress, SetupCheck } from '../backend/types'
import { formatAgo, formatCount, formatSpan } from '../i18n/format'
import { i18n, LOCALES, t, tBackend, tId, tn } from '../i18n/index.svelte'
import { optionalAndMissing, runtimeNeeded } from '../settings/rules'
import { compileFraction, shownRun } from './playView'
import type { RunState } from './run'
import type { Stores } from './stores'

export interface CheckRowModel {
  id: string
  tone: 'ok' | 'warn' | 'bad' | 'rec' | 'busy'
  title: string
  /** What was found (the measured fact), else the backend's own sentence. */
  detail: string
  /** More about it than a row needs, shown when the pointer rests on it (how long the shaders took). */
  note?: string
  /** What the check wants ("needs 572.16 or newer"); null when there is none or it says what `detail` says. */
  expected: string | null
  flags: ('admin' | 'restart')[]
  /** The share done (0 to 1) of a busy row that knows it; null otherwise. */
  progress: number | null
  /** The runtimes row only: the packages that are on disk, each with a button to open its folder. */
  folders?: { id: string; name: string }[]
  action:
    | { kind: 'fix'; label: string }
    | { kind: 'stop-fix' }
    | { kind: 'compile' }
    | { kind: 'install-runtimes' }
    | { kind: 'reinstall-runtimes'; ids: string[] }
    | { kind: 'import-runtime'; id: string }
    | null
}

export interface CheckRowsInput {
  checks: SetupCheck[]
  run: RunState
  prepare: PrepareState
  /** PLAY starts the native engine where there is another: the usual engine's shaders are nobody's concern, and it makes its own as it starts. */
  native?: boolean
  stats: LauncherStats | null
  packages: Package[]
  /** The fix under way, when it says what it is doing (`SetupStore.fixProgress`); null or absent otherwise. */
  fixProgress?: RuntimeProgress | null
  /** An install of the runtimes just ended with a package still missing: offer to pick its files instead. */
  installFailed?: boolean
  /** An install or import of runtime files is running (the backend's progress events); null or absent otherwise. */
  runtimeProgress?: RuntimeProgress | null
  /** The card: it decides which packages count (`runtimeNeeded`); null or absent is a card not known yet. */
  hardware?: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null
}

/** "Fix all" leaves them to their buttons (as `SetupStore.fixAll` does): those that only open a page, and the driver the player is asked about. */
const LINK_FIX_IDS: ReadonlySet<string> = new Set(['gpu', 'driver', 'bc250', 'bc250_own'])

const TONES: Record<SetupCheck['status'], CheckRowModel['tone']> = { ok: 'ok', warn: 'warn', bad: 'bad', info: 'rec' }

function factText(fact: { text: string; vars: Record<string, string> }): string {
  return tBackend(fact.text, fact.vars)
}

function backendRow(check: SetupCheck): CheckRowModel {
  const measured = check.measured ? factText(check.measured) : null
  const wanted = check.expected ? factText(check.expected) : null
  const flags: CheckRowModel['flags'] = []
  if (check.fix && check.admin) flags.push('admin')
  if (check.fix && check.reboot) flags.push('restart')
  return {
    id: check.id,
    tone: TONES[check.status],
    title: tId(`check.${check.id}.title`, check.title),
    detail: measured ?? tBackend(check.detail),
    expected: wanted && wanted !== measured ? t('setup.needs', { what: wanted }) : null,
    flags,
    progress: null,
    action: check.fix ? { kind: 'fix', label: tId(`check.${check.id}.fix`, check.fix) } : null,
  }
}

const MB = 1024 * 1024
const megabytes = (bytes: number): string => formatCount(Math.max(1, Math.round(bytes / MB)))

/** A check whose fix is under way and says what it does: Proton's set-up, which downloads up to 600 MB. */
function fixingRow(check: SetupCheck, working: RuntimeProgress): CheckRowModel {
  const { bytes, total } = working
  const known = total !== null && total > 0
  return {
    ...backendRow(check),
    tone: 'busy',
    detail: known
      ? t('update.downloading', { done: megabytes(bytes), size: megabytes(total) })
      : t('setup.proton.working'),
    expected: null,
    flags: [],
    progress: known ? Math.min(1, Math.max(0, bytes / total)) : null,
    action: { kind: 'stop-fix' },
  }
}

/** What the launcher remembers of the pipelines, when it knows it: the last check, the first preparation, the last game. */
function shaderFacts(stats: LauncherStats | null): string[] {
  if (!stats) return []
  const facts: string[] = []
  // The last check, a PLAY start's or a Compile only's; one under a second (nothing to make) is not "0 sec".
  if (typeof stats.lastCheckSecs === 'number') {
    const quick = stats.lastCheckSecs < 0.5
    facts.push(
      quick ? t('setup.shaders.checked_quick') : t('setup.shaders.checked', { time: formatSpan(stats.lastCheckSecs) }),
    )
  }
  if (typeof stats.lastFullPrecompileSecs === 'number') {
    facts.push(t('setup.shaders.first_prep', { time: formatSpan(stats.lastFullPrecompileSecs) }))
  }
  const played = stats.lastStopAt ?? stats.lastStartAt
  if (typeof played === 'number') facts.push(t('setup.shaders.last_played', { ago: formatAgo(played) }))
  return facts
}

function shadersRow(actual: RunState, prepare: PrepareState, stats: LauncherStats | null): CheckRowModel {
  const title = t('setup.shaders.title')
  // A new driver's compile reads its kept shaders back before the pipelines: that is the start of the pipelines.
  const run = shownRun(actual, prepare)
  const none = { expected: null, flags: [] }
  if (run.kind === 'preparing') {
    // The share done, as on PLAY: null until the backend counts, and a step with nothing to do (0 of 0) is complete.
    const progress = compileFraction(run)
    const counts = progress !== null ? { done: formatCount(run.done ?? 0), total: formatCount(run.total ?? 0) } : null
    const detail = counts
      ? t(run.step === 'shaders' ? 'setup.shaders.translating' : 'setup.shaders.compiling', counts)
      : t('setup.shaders.preparing')
    return { id: 'shaders', tone: 'busy', title, detail, progress, action: null, ...none }
  }
  if (prepare === 'not_prepared' || prepare === 'new_driver' || prepare === 'unknown') {
    // Unknown (a new leonida.exe alone, an older record, an identity part not read): the next start may compile first.
    // Neutral like the other two: not OK, not to fix, with Compile now.
    const detail = t(
      prepare === 'new_driver'
        ? 'setup.shaders.new_driver'
        : prepare === 'unknown'
          ? 'setup.shaders.may_compile'
          : 'setup.shaders.not_compiled',
    )
    return { id: 'shaders', tone: 'rec', title, detail, progress: null, action: { kind: 'compile' }, ...none }
  }
  const ready = stats?.ready
  const count = typeof ready === 'number' ? tn('setup.shaders.ready', ready) : t('setup.shaders.ready_unknown')
  const note = shaderFacts(stats).join(' · ')
  return {
    id: 'shaders',
    tone: 'ok',
    title,
    detail: count,
    ...(note && { note }),
    progress: null,
    action: null,
    ...none,
  }
}

function runtimesRow(
  all: Package[],
  installFailed: boolean,
  working: RuntimeProgress | null,
  hardware: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null,
): CheckRowModel | null {
  const title = t('setup.runtimes.title')
  if (working) {
    const known = working.total !== null && working.total > 0
    return {
      id: 'runtimes',
      tone: 'busy',
      title,
      detail: tBackend(working.message),
      expected: null,
      flags: [],
      progress: known ? Math.min(1, Math.max(0, working.bytes / (working.total ?? 1))) : null,
      action: null,
    }
  }
  // A package installed only on request (Intel's XeSS) that is not there is neither counted nor named.
  const packages = all.filter((p) => !optionalAndMissing(p))
  if (packages.length === 0) return null
  const names = (list: Package[]): string => list.map((p) => tBackend(p.title)).join(', ')
  // Only the packages this card uses count; the others are named, not counted, and not installed from here.
  const used = packages.filter((p) => runtimeNeeded(p.id, hardware))
  const unused = packages.filter((p) => !runtimeNeeded(p.id, hardware) && p.status !== 'Verified')
  const notUsed = unused.length > 0 ? t('setup.runtimes.not_used', { names: names(unused) }) : null
  const missing = used.filter((p) => p.status === 'Missing')
  // Files that are there but do not match their SHA-256 (the backend calls them `Installed`) are not fine either.
  const mismatched = used.filter((p) => p.status === 'Installed')
  const first = used.find((p) => p.status !== 'Verified')
  const folders = packages.filter((p) => p.status !== 'Missing').map((p) => ({ id: p.id, name: tBackend(p.title) }))
  if (!first) {
    return {
      id: 'runtimes',
      tone: 'ok',
      title,
      detail: [t('setup.runtimes.ready'), notUsed].filter(Boolean).join(' · '),
      expected: null,
      flags: [],
      progress: null,
      folders,
      action: null,
    }
  }
  const said: string[] = []
  if (missing.length > 0) said.push(t('setup.runtimes.missing', { names: names(missing) }))
  if (mismatched.length > 0) said.push(t('setup.runtimes.hash_mismatch', { names: names(mismatched) }))
  if (notUsed) said.push(notUsed)
  // `install(null)` fetches every missing package: a mismatch, or a missing package this card does not use, needs the
  // install by id of the ones it uses.
  const action: CheckRowModel['action'] = installFailed
    ? { kind: 'import-runtime', id: first.id }
    : mismatched.length > 0 || unused.some((p) => p.status === 'Missing')
      ? { kind: 'reinstall-runtimes', ids: used.filter((p) => p.status !== 'Verified').map((p) => p.id) }
      : { kind: 'install-runtimes' }
  return {
    id: 'runtimes',
    tone: 'warn',
    title,
    detail: said.join(' · '),
    expected: null,
    flags: [],
    progress: null,
    folders,
    action,
  }
}

export function checkRows(i: CheckRowsInput): CheckRowModel[] {
  const { fixProgress } = i
  const rows = i.checks.map((check) =>
    fixProgress?.id === check.id ? fixingRow(check, fixProgress) : backendRow(check),
  )
  if (!i.native) rows.push(shadersRow(i.run, i.prepare, i.stats))
  const runtimes = runtimesRow(i.packages, i.installFailed ?? false, i.runtimeProgress ?? null, i.hardware ?? null)
  if (runtimes) rows.push(runtimes)
  return rows
}

const isToFix = (row: CheckRowModel): boolean => row.tone === 'warn' || row.tone === 'bad'

/** What a row is about, for the page's groups. */
export type CheckTopic = 'card' | 'windows' | 'game'
export const CHECK_TOPICS: readonly CheckTopic[] = ['card', 'windows', 'game']

const TOPIC: Record<string, CheckTopic> = {
  gpu: 'card',
  driver: 'card',
  nvprofile: 'card',
  gpupref: 'card',
  vulkan_driver: 'card',
  bc250: 'card',
  bc250_own: 'card',
  hags: 'windows',
  gamemode: 'windows',
  rebar: 'card',
  pagefile: 'windows',
  memory: 'windows',
  memory_channels: 'windows',
  microcode: 'windows',
  platform_tick: 'windows',
  overlays: 'windows',
  remappers: 'windows',
  // Linux: the system's own memory settings, and what runs a Windows program there.
  swap: 'windows',
  maxmap: 'windows',
  runner: 'windows',
  // A Mac: Wine and what Apple gives for it.
  wine: 'card',
  power: 'windows',
  d3dcompiler: 'windows',
}

export interface CheckGroups {
  /** What the player has to see: to fix, to do or at work, whatever it is about. */
  now: CheckRowModel[]
  /** The rest, by topic, in the page's order; a topic without rows is left out. */
  fine: { topic: CheckTopic; rows: CheckRowModel[] }[]
}

/** The rows as the page shows them: what is to do on top, what is fine by topic under it. */
export function groupChecks(rows: CheckRowModel[]): CheckGroups {
  const now = rows.filter((row) => isToFix(row) || isToDo(row) || row.tone === 'busy')
  const rest = rows.filter((row) => !now.includes(row))
  return {
    now,
    fine: CHECK_TOPICS.map((topic) => ({
      topic,
      rows: rest.filter((row) => (TOPIC[row.id] ?? 'game') === topic),
    })).filter((group) => group.rows.length > 0),
  }
}

/** The number the PC SETUP badge shows: the rows the page itself counts as to fix (warn and bad), runtime packages included. */
export function setupToFix(i: CheckRowsInput): number {
  return setupSummary(checkRows(i)).toFix
}

/**
 * The rows PC SETUP counts as to fix, in page order, from the stores the way the page reads them: the top bar badge
 * counts them and PLAY's status line names them, so both always agree.
 */
export function setupIssues(s: {
  setup: Pick<Stores['setup'], 'checks' | 'fixProgress'>
  hardware: Pick<Stores['hardware'], 'current'>
  run: Pick<Stores['run'], 'state'>
  prepare: Pick<Stores['prepare'], 'state'>
  stats: Pick<Stores['stats'], 'current'>
  runtimes: Pick<Stores['runtimes'], 'packages' | 'progress'>
}): CheckRowModel[] {
  return checkRows({
    checks: s.setup.checks,
    fixProgress: s.setup.fixProgress,
    run: s.run.state,
    prepare: s.prepare.state,
    stats: s.stats.current,
    packages: s.runtimes.packages,
    runtimeProgress: s.runtimes.progress,
    hardware: s.hardware.current,
  }).filter(isToFix)
}

/**
 * A row that offers what the player should run, not fix: the Shaders row with Compile now (not compiled yet, a new
 * driver, a version the launcher has no record for). It is not fine, and not a problem either (the badge and PLAY's
 * line do not count it).
 */
function isToDo(row: CheckRowModel): boolean {
  return row.action?.kind === 'compile'
}

/**
 * Rows that are fine (ok, and rec: a recommendation, unless it is to do), the total, the rows to fix (warn and bad) and
 * the rows to do (`isToDo`). A busy row is still at work: none of them.
 */
export function setupSummary(rows: CheckRowModel[]): { ok: number; total: number; toFix: number; toDo: number } {
  const toFix = rows.filter(isToFix).length
  const toDo = rows.filter(isToDo).length
  const ok = rows.filter((r) => (r.tone === 'ok' || r.tone === 'rec') && !isToDo(r)).length
  return { ok, total: rows.length, toFix, toDo }
}

/** What "Fix all" can apply: the warn and bad rows with a fix of their own (not a link to a page). */
export function fixableCount(rows: CheckRowModel[]): number {
  return rows.filter(
    (r) => (r.tone === 'warn' || r.tone === 'bad') && r.action?.kind === 'fix' && !LINK_FIX_IDS.has(r.id),
  ).length
}

/** Gigabytes (binary) of a byte count, one decimal at most, in the language's number format. */
export function formatGb(bytes: number): string {
  return new Intl.NumberFormat(LOCALES[i18n.lang], { maximumFractionDigits: 1 }).format(bytes / 1024 ** 3)
}
