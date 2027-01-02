import type { Backend } from '../index'
import type { Commands } from '../commands'
import type { Dialogs } from '../dialogs'
import type { Events, Unlisten } from '../events'
import type {
  BugReport,
  GameFilesProgress,
  LauncherStats,
  LogLine,
  ModChangeKind,
  ModLook,
  ModProgress,
  ModSetting,
  ModSource,
  ModStatus,
  ModsReport,
  Package,
  ProcessStatus,
  RuntimeProgress,
  TexturesAhead,
  CardTextures,
  UpdateProgress,
} from '../types'
import type { WindowControls } from '../window'
import { catalogueMods, lookAt, sampleMods, sampleOffers, sampleSheet, settle } from './mods'
import { isScenarioName, scenarios, type ScenarioName, type StatusStep } from './scenarios'

/**
 * The scenario named by `?scenario=` in the page's query string; `ready` when absent or unknown.
 * `?gpu=<name>` (see `gpuFromSearch`) swaps the mock's card, to preview card-dependent screens.
 */
export function scenarioFromSearch(search: string): ScenarioName {
  const name = new URLSearchParams(search).get('scenario')
  return isScenarioName(name) ? name : 'ready'
}

const GPU_ALIASES: Record<string, string> = {
  rtx3090: 'NVIDIA GeForce RTX 3090',
  rtx2080: 'NVIDIA GeForce RTX 2080',
  rtx4070: 'NVIDIA GeForce RTX 4070',
  rx7900: 'AMD Radeon RX 7900 XTX',
}

/** The card named by `?gpu=` (a short alias such as `rtx3090`, or a raw name); null when absent or blank. */
export function gpuFromSearch(search: string): string | null {
  const raw = new URLSearchParams(search).get('gpu')?.trim()
  if (!raw) return null
  // Own keys only: `constructor` or `toString` is a raw name, not a lookup into Object's prototype.
  const alias = raw.toLowerCase()
  return Object.hasOwn(GPU_ALIASES, alias) ? GPU_ALIASES[alias]! : raw
}

/** The window's language named by `?lang=`, for a preview; null when absent. */
export function langFromSearch(search: string): string | null {
  return new URLSearchParams(search).get('lang')
}

/**
 * `?mods=catalogue` shows the mods the launcher ships instead of the samples, none of them there; `?mods=installed` the
 * same with two of them installed.
 */
export function modsFromSearch(search: string): 'catalogue' | 'installed' | null {
  const asked = new URLSearchParams(search).get('mods')
  return asked === 'catalogue' || asked === 'installed' ? asked : null
}

export interface MockOptions {
  /** The Mods page shows the catalogue the launcher ships (see `modsFromSearch`). */
  mods?: 'catalogue' | 'installed' | null
  /** Replaces the scenario's saved language. */
  lang?: string | null
  /** Replaces the scenario's `hardware.gpu` (and the prepared-for card); the prepare state stays the scenario's. */
  gpu?: string | null
}

/** The inactive, not failed status that ends a shader preparation (its kind and flag are set per run). */
const ended: ProcessStatus = {
  kind: 'shaders',
  active: false,
  message: '',
  done: null,
  total: null,
  failed: false,
  diagnostic: false,
  reason: null,
  playedSecs: null,
}

/** What `prepare_report` makes, in the shape of a real one. */
function sampleReport(crash: boolean): BugReport {
  const seconds = (at: number) => String(at % 60).padStart(2, '0')
  return {
    v: '2.2.0',
    bug: crash ? 'gpu:887a0005' : 'manual',
    title: crash ? 'Graphics device lost (0x887a0005)' : 'Sent by a player',
    pc: [
      'System: Windows 11 (25H2)',
      'GPU: NVIDIA GeForce RTX 4070, 12 GB VRAM, driver 999.99',
      'RAM: 32 GB',
      'CPU: Sample processor',
      'Profile: Series X',
      'Upscaler: dlss (quality)',
    ].join('\n'),
    log: [
      '[launcher] Play • <mandy>\\leonida.exe',
      ...Array.from({ length: 60 }, (_, i) => `[stderr] 05:52:${seconds(i)}  INFO sample line ${i + 1}, folder=<data>`),
    ].join('\n'),
  }
}

function bus<T>(): { on(h: (p: T) => void): Unlisten; emit(p: T): void } {
  const handlers = new Set<(p: T) => void>()
  return {
    on(h) {
      handlers.add(h)
      return () => {
        handlers.delete(h)
      }
    },
    emit(p) {
      for (const h of [...handlers]) h(p)
    },
  }
}

/** A backend that plays one scenario's sample data: all state lives inside the returned object. */
export function createMockBackend(name: ScenarioName, options: MockOptions = {}): Backend {
  const base = scenarios[name]
  const gpu = options.gpu
  const scenario = gpu
    ? {
        ...base,
        hardware: { ...base.hardware, gpu },
        stats: {
          ...base.stats,
          preparedFor: base.stats.preparedFor && { ...base.stats.preparedFor, gpu },
        },
      }
    : base

  let currentSave = scenario.currentSave
  const statusBus = bus<ProcessStatus>()
  const logBus = bus<LogLine[]>()
  const filesBus = bus<GameFilesProgress>()
  const runtimeBus = bus<RuntimeProgress>()
  const updateBus = bus<UpdateProgress>()
  const statsBus = bus<LauncherStats>()
  const modBus = bus<ModProgress>()
  const texturesBus = bus<TexturesAhead>()

  let timers: ReturnType<typeof setTimeout>[] = []
  let lastKind: ProcessStatus['kind'] = 'play'
  let loaded = false
  let packages: Package[] = scenario.packages
  let settings = scenario.settings
  let mods: ModsReport = options.mods ? catalogueMods(options.mods) : sampleMods()
  let textures: TexturesAhead = {
    there: scenario.nativeEngine.there,
    made: 0,
    drive: 'C:',
    free: 120 * 1024 ** 3,
    running: false,
    done: 0,
    of: 0,
    left: 0,
    ready: null,
    why: null,
  }
  let cardTextures: CardTextures = {
    there: scenario.nativeEngine.there,
    folder: 'C:\\Example\\cache\\native\\gdeflate',
    bytes: 0,
    drive: 'C:',
    free: 120 * 1024 ** 3,
  }
  let looked: ModLook | null = null
  /** The mods folder before each change, the last one at the end: what "Undo" goes back to. */
  const before: ModsReport[] = []
  const noted = (what: ModChangeKind, name: string, next: ModsReport, versions = mods.history.versions): void => {
    before.push(mods)
    mods = { ...next, history: { ...next.history, undo: { what, name }, versions, bytes: 3_145_728 } }
  }
  let sheet = sampleSheet()
  let sources: ModSource[] = []
  const nameOf = (file: string): string =>
    [...mods.mods, ...mods.imported].find((mod) => mod.files.includes(file))?.name ?? file
  // 14 h 32 min.
  let played = 52379

  const clearTimers = (): void => {
    for (const t of timers) clearTimeout(t)
    timers = []
  }

  const runScript = (script: StatusStep[]): void => {
    clearTimers()
    let at = 0
    for (const step of script) {
      at += step.delayMs
      timers.push(
        setTimeout(() => {
          if (step.status) {
            lastKind = step.status.kind
            statusBus.emit(step.status)
          }
          if (step.log) logBus.emit(step.log)
        }, at),
      )
    }
  }

  const listenStatus = (h: (s: ProcessStatus) => void): Promise<Unlisten> => {
    const off = statusBus.on(h)
    if (scenario.startOnLoad && !loaded) {
      loaded = true
      runScript(scenario.statusScript)
    }
    return Promise.resolve(off)
  }

  const commands: Commands = {
    benchmarkHistory: () => Promise.resolve({ active: false, runs: [] }),
    startBenchmark: () => Promise.reject(new Error('VIrage is available in the desktop launcher.')),
    stopBenchmark: () => Promise.resolve(),
    saveBenchmarkReport: () => Promise.resolve(false),
    saveBenchmarkFrames: () => Promise.resolve(false),
    bootstrap: () => {
      const boot = scenario.bootstrap
      const { lang } = options
      return Promise.resolve(lang ? { ...boot, config: { ...boot.config, language: lang } } : boot)
    },
    findGame: () => Promise.resolve(null),
    gameNear: () => Promise.resolve(null),
    startCheck: () => Promise.resolve(scenario.startCheck),
    // (One of them asks about unsaved work.)
    quitApps: (pids) => Promise.resolve(pids.includes(3) ? ['Pages'] : []),
    // (As before anybody keeps it for Mandy: the player is asked.)
    fetchMetal: () => Promise.reject(new Error('[offline] Nobody answers')),
    metalImage: () => Promise.resolve(null),
    takeMetal: () => {
      scenario.startCheck = { ...scenario.startCheck, metal: false }
      return Promise.resolve()
    },
    startProcess: (_config, kind, diagnostic) => {
      loaded = true
      const script = scenario.statusScript.map((s) =>
        s.status ? { ...s, status: { ...s.status, kind, diagnostic } } : s,
      )
      // A shader preparation ("Compile only") ends with its own inactive status; a PLAY run goes on into the game.
      if (kind === 'shaders') script.push({ delayMs: 600, status: { ...ended, kind, diagnostic } })
      runScript(script)
      return Promise.resolve()
    },
    stopProcess: () => {
      clearTimers()
      statusBus.emit({
        kind: lastKind,
        active: true,
        message: 'Stopping',
        done: null,
        total: null,
        failed: false,
        diagnostic: false,
        reason: null,
        playedSecs: null,
      })
      timers.push(
        setTimeout(() => {
          statusBus.emit({
            kind: lastKind,
            active: false,
            message: 'Stopped',
            done: null,
            total: null,
            failed: false,
            diagnostic: false,
            reason: null,
            playedSecs: 754,
          })
        }, scenario.stopDelayMs),
      )
      return Promise.resolve()
    },
    pcChecks: () => Promise.resolve(scenario.checks),
    pcFix: (_config, id) => Promise.resolve(`Fixed ${id} (sample).`),
    cancelPcFix: () => Promise.resolve(),
    loadSettings: () => Promise.resolve(settings),
    saveSettings: (_dataDir, changes) => {
      // As the file: a setting at its default is not in it.
      settings = Object.fromEntries(
        Object.entries({ ...settings, ...changes }).filter(
          ([key, value]) => value !== 'default' || key === 'resolution',
        ),
      )
      return Promise.resolve(settings)
    },
    saveConfig: () => Promise.resolve(),
    checkPath: () => Promise.resolve(),
    checkUpdate: () => (scenario.sitesSilent ? Promise.reject(scenario.sitesSilent) : Promise.resolve(scenario.update)),
    lookAtZip: (path) => Promise.resolve({ ...scenario.givenZip, path }),
    installZip: () => Promise.resolve(null),
    olderVersions: () =>
      Promise.resolve([
        { version: '2.2.1', date: '2026-12-25' },
        { version: '2.2.0', date: '2026-12-24' },
      ]),
    fetchOlder: (version) => Promise.resolve({ ...scenario.givenZip, version, origin: 'official', older: true }),
    teamMessage: () => Promise.resolve(scenario.message),
    openMessageLink: () => Promise.resolve(),
    installUpdate: () => {
      updateBus.emit({ stage: 'downloading', message: 'Downloading (sample)', bytes: 1_048_576, total: 12_582_912 })
      return Promise.resolve({
        ...scenario.update,
        currentVersion: scenario.update.latestVersion,
        updateAvailable: false,
      })
    },
    checkGameFiles: () => {
      filesBus.emit({ doneFiles: 1, totalFiles: 2, doneBytes: 512, totalBytes: 1024, file: 'sample.bin' })
      return Promise.resolve({ state: 'ok', total: 2, problems: [], bytes: 1024, seconds: 1, checkedAt: 1_765_000_000 })
    },
    cancelGameFilesCheck: () => Promise.resolve(),
    hardwareInfo: () => Promise.resolve(scenario.hardware),
    launcherStats: () => Promise.resolve(scenario.stats),
    runtimeStatus: () => Promise.resolve(packages),
    installRuntimes: (_exe, id) => {
      runtimeBus.emit({ id: id ?? 'all', message: 'Installing (sample)', bytes: 1024, total: 2048 })
      packages = packages.map((p) =>
        id === null || p.id === id ? { ...p, status: 'Verified', missing: [], mismatched: [] } : p,
      )
      return Promise.resolve(packages)
    },
    removeRuntime: (_exe, id) => {
      packages = packages.map((p) =>
        p.id === id
          ? { ...p, status: 'Missing', missing: p.missing.length > 0 ? p.missing : [p.id], mismatched: [] }
          : p,
      )
      return Promise.resolve(packages)
    },
    importRuntime: (_exe, id) => {
      packages = packages.map((p) => (p.id === id ? { ...p, status: 'Verified', missing: [], mismatched: [] } : p))
      return Promise.resolve(packages)
    },
    modsStatus: () => Promise.resolve(mods),
    installMod: (_exe, id) => {
      const found = mods.mods.find((m) => m.id === id)
      if (!found) return Promise.reject(new Error(`${id} is not in the mods catalogue`))
      if (found.pending) return Promise.reject(new Error(`${found.name} has no checked SHA-256 yet (sample)`))
      modBus.emit({ id, bytes: found.size / 2, total: found.size })
      const old = { id, name: found.name, version: found.installedVersion ?? '', at: Math.floor(Date.now() / 1000) }
      const updates = found.state === 'update'
      const versions = [...(updates ? [old] : []), ...mods.history.versions.filter((one) => one.id !== id)]
      const next: ModsReport = {
        ...mods,
        mods: settle(
          mods.mods.map((m) =>
            m.id === id
              ? { ...m, state: 'installed', installedVersion: m.version, changed: [], files: [`${m.id}.asi`] }
              : m,
          ),
        ),
      }
      noted(updates ? 'update' : 'install', found.name, next, versions)
      return Promise.resolve({ report: mods, kept: [] })
    },
    modChanges: (_exe, id) => {
      const found = mods.mods.find((m) => m.id === id)
      if (!found) return Promise.reject(new Error(`unknown mod ${id}`))
      const own = found.parts.length > 0 ? found.parts : found.files
      const changes = { added: ['new/sky.dds'], replaced: own, kept: [`${id}.ini`], removed: ['old/sky.dds'] }
      return Promise.resolve({ ...changes, digest: id })
    },
    forgetModChanges: () => Promise.resolve(),
    lookAtMod: (_exe, paths) => {
      const answer = lookAt(paths[0]!, mods.folder)
      if (answer.kind === 'ready') looked = answer.look
      return Promise.resolve(answer)
    },
    importMod: (_exe, digest) => {
      if (looked?.digest !== digest) return Promise.reject(new Error('[mod-changed] Give it again (sample)'))
      const { name, version, from, files } = looked
      const id = `import-${name.toLowerCase()}`
      const size = files.reduce((sum, file) => sum + file.size, 0)
      const loaded = files.map((file) => file.to).filter((to) => to.endsWith('.asi'))
      const parts = files.map((file) => file.to)
      const made = { id, name, version, from, size, files: loaded, off: false }
      const mod = { ...made, changed: [], needs: [], missingNeeds: [], parts }
      noted('import', name, { ...mods, imported: [...mods.imported.filter((other) => other.id !== id), mod] })
      return Promise.resolve({ report: mods, kept: [] })
    },
    adoptMod: (_exe, files) => {
      const name = files[0]!.replace(/\.[^.]+$/, '')
      const size = mods.others.find((file) => files.includes(file.name))?.size ?? 0
      const mod = { id: `import-${name.toLowerCase()}`, name, version: '', from: '', size, files, off: false }
      const next: ModsReport = {
        ...mods,
        mods: mods.mods.map((m) =>
          m.files.some((file) => files.includes(file)) ? { ...m, state: 'notInstalled', files: [] } : m,
        ),
        imported: [...mods.imported, { ...mod, changed: [], needs: [], missingNeeds: [], parts: files }],
        others: mods.others.filter((file) => !files.includes(file.name)),
      }
      noted('adopt', name, next)
      return Promise.resolve({ report: mods, kept: [] })
    },
    removeMod: (_exe, id) => {
      const next: ModsReport = {
        ...mods,
        imported: mods.imported.filter((m) => m.id !== id),
        mods: settle(
          mods.mods.map((m) =>
            m.id === id ? { ...m, state: 'notInstalled', installedVersion: null, files: [], off: false } : m,
          ),
        ),
      }
      noted('remove', [...mods.mods, ...mods.imported].find((m) => m.id === id)?.name ?? id, next)
      return Promise.resolve({ report: mods, kept: [] })
    },
    switchMods: (_exe, files, on) => {
      const next: ModsReport = {
        ...mods,
        mods: settle(mods.mods.map((m) => (m.files.some((name) => files.includes(name)) ? { ...m, off: !on } : m))),
        imported: mods.imported.map((m) => (m.files.some((name) => files.includes(name)) ? { ...m, off: !on } : m)),
        others: mods.others.map((f) => (files.includes(f.name) ? { ...f, enabled: on } : f)),
      }
      noted(on ? 'on' : 'off', nameOf(files[0]!), next)
      return Promise.resolve({ report: mods, kept: [] })
    },
    modSources: () => Promise.resolve(sources),
    addModSource: (url) => {
      if (/refused/.test(url)) return Promise.reject(new Error('[source-nothing] No list of mods (sample)'))
      sources = [...sources.filter((one) => one.url !== url), { url, name: 'Sample source' }]
      return Promise.resolve(url)
    },
    removeModSource: (url) => {
      sources = sources.filter((one) => one.url !== url)
      return Promise.resolve(sources)
    },
    modSourceOffers: () => Promise.resolve(sampleOffers()),
    fetchSourceMod: (_url, id) => Promise.resolve(`C:\\Example\\${id}.zip`),
    forgetSourceMod: () => Promise.resolve(),
    openSourceModPage: () => Promise.resolve(),
    saveModOrder: (_exe, names) => {
      const place = (row: { name: string }): number => names?.indexOf(row.name) ?? 0
      const rows = [...mods.order.rows].sort((a, b) => (names ? place(a) - place(b) : a.name < b.name ? -1 : 1))
      mods = { ...mods, order: { ...mods.order, rows, own: names !== null } }
      return Promise.resolve({ report: mods, kept: [] })
    },
    backToGoodMods: () => {
      const { recovery } = mods
      const good = { on: [], off: [], gone: recovery.good?.gone ?? [] }
      noted('good', '', {
        ...mods,
        mods: settle(mods.mods.map((m) => (recovery.good?.on.includes(m.name) ? { ...m, off: false } : m))),
        others: mods.others.map((f) => (recovery.good?.off.includes(f.name) ? { ...f, enabled: false } : f)),
        recovery: { ...recovery, good },
      })
      return Promise.resolve({ report: mods, kept: [] })
    },
    modsFailureSeen: () => {
      mods = { ...mods, recovery: { ...mods.recovery, failed: false } }
      return Promise.resolve()
    },
    modSettings: () => Promise.resolve([sheet]),
    saveModSettings: (_exe, files, seen, changes) => {
      if (seen.sha256 !== sheet.sha256) return Promise.reject(new Error('[mod-since] The file changed (sample)'))
      const same = (a: ModSetting, b: ModSetting): boolean =>
        a.section === b.section && a.key === b.key && a.nth === b.nth
      const entries = sheet.entries.map((entry) => changes.find((change) => same(change, entry)) ?? entry)
      sheet = { ...sheet, sha256: `${sheet.sha256}+`, entries }
      noted('settings', nameOf(files[0]!), mods)
      return Promise.resolve({ report: mods, kept: [] })
    },
    undoModChange: () => {
      const last = before.pop()
      if (!last) return Promise.reject(new Error('There is nothing to take back'))
      mods = last
      return Promise.resolve({ report: mods, kept: [] })
    },
    modVersionBack: (_exe, id) => {
      const old = mods.history.versions.find((one) => one.id === id)
      const mod = mods.mods.find((m) => m.id === id)
      if (!old || !mod) return Promise.reject(new Error('That version is no longer kept'))
      const swap = (m: ModStatus): ModStatus =>
        m.id === id
          ? { ...m, installedVersion: old.version, state: old.version === m.version ? 'installed' : 'update' }
          : m
      const versions = mods.history.versions.map((one) =>
        one.id === id ? { ...one, version: mod.installedVersion ?? '' } : one,
      )
      noted('back', old.name, { ...mods, mods: mods.mods.map(swap) }, versions)
      return Promise.resolve({ report: mods, kept: [] })
    },
    clearModHistory: () => {
      before.length = 0
      mods = { ...mods, history: { ...mods.history, undo: null, versions: [], bytes: 0 } }
      return Promise.resolve({ report: mods, kept: [] })
    },
    modProfile: (_exe, action, active) => {
      const names = [...(mods.profiles?.saved ?? []), active]
      if ('name' in action && action.kind !== 'select' && names.includes(action.name)) {
        return Promise.reject(new Error('There is already a profile of that name.'))
      }
      const next = 'name' in action ? action.name : 'Default'
      const kept = action.kind === 'rename' || action.kind === 'delete' ? names.filter((n) => n !== active) : names
      const on = action.kind !== 'create'
      mods = {
        ...mods,
        ...(action.kind === 'rename'
          ? {}
          : {
              mods: mods.mods.map((m) => (m.files.length > 0 ? { ...m, off: !on } : m)),
              imported: mods.imported.map((m) => ({ ...m, off: !on })),
              others: mods.others.map((f) => ({ ...f, enabled: on })),
            }),
        profiles: { active: next, saved: kept.filter((n) => n !== next), pending: false },
        history: { ...mods.history, undo: null },
      }
      return Promise.resolve({ report: mods, kept: [] })
    },
    checkModRelease: () => Promise.resolve({ tag: 'v9.1.0', newer: true }),
    openModPage: () => Promise.resolve(),
    findSaves: async () => {
      if (scenario.searchMs) await new Promise((resolve) => setTimeout(resolve, scenario.searchMs))
      return (
        scenario.foundSaves ?? [
          {
            savesDir: 'C:\\Example\\Older\\data\\7952987A\\saves',
            kind: 'folder',
            label: 'Older',
            slots: 3,
            newest: 1_765_000_000,
            copied: 0,
            bytes: 0,
            title: 'Sample chapter',
            auto: true,
            current: true,
            dataDir: 'C:\\Example\\Older\\data',
          },
          {
            savesDir: 'C:\\Example\\Mandy15\\data\\7952987A\\saves',
            kind: 'mandy15',
            label: '',
            slots: 2,
            newest: 1_764_000_000,
            copied: 0,
            bytes: 0,
            title: 'Sample prologue',
            auto: false,
            current: false,
            dataDir: null,
          },
          // One save the game took out of the way of a new one: it goes back alone.
          {
            savesDir: 'C:\\Example\\Mandy2\\data\\7952987A\\saves-set-aside\\SARC0001~sample.0',
            kind: 'setAside',
            label: '',
            slots: 1,
            newest: 1_764_950_000,
            copied: 0,
            bytes: 412_000,
            title: 'Sample chapter',
            auto: false,
            current: false,
            dataDir: null,
          },
          // Two a day before an online game, as many as the game keeps.
          ...Array.from({ length: 18 }, (_, at) => {
            const day = String(5 - Math.floor(at / 2) > 0 ? 5 - Math.floor(at / 2) : 35 - Math.floor(at / 2)).padStart(
              2,
              '0',
            )
            const label = `2025-${at < 10 ? '12' : '11'}-${day}_${at % 2 === 0 ? '213005' : '184512'}`
            return {
              savesDir: `C:\\Example\\Mandy2\\data\\7952987A\\online\\saves-${label}`,
              kind: 'beforeOnline' as const,
              label,
              slots: 3,
              newest: 1_764_900_000 - at * 40_000,
              copied: 1_764_966_605 - at * 40_000,
              bytes: 0,
              title: at < 12 ? 'Sample chapter' : 'Sample prologue',
              auto: at % 3 === 0,
              current: false,
              dataDir: null,
            }
          }),
          {
            savesDir: 'C:\\Example\\Mandy2\\data\\7952987A\\saves-backup-1763000000',
            kind: 'mandyCopy',
            label: '',
            slots: 12,
            newest: 1_762_900_000,
            copied: 1_763_000_000,
            bytes: 0,
            title: null,
            auto: false,
            current: false,
            dataDir: null,
          },
        ]
      )
    },
    // Mandy holds a save already: the start's import notice stays away (a test answers 0 slots to see it).
    currentSave: () => Promise.resolve(currentSave),
    importSaves: (source, dataDir) => {
      if (scenario.importRefused) return Promise.resolve(scenario.importRefused)
      const from = scenario.foundSaves?.find(({ savesDir }) => savesDir === source)
      if (from) currentSave = { slots: from.slots, newest: from.newest, title: from.title, auto: from.auto }
      return Promise.resolve({
        ...(source.includes('saves-set-aside')
          ? { code: 'putBack' as const, folder: `${dataDir}\\7952987A\\saves-set-aside\\SARC0001~sample.1` }
          : { code: 'imported' as const, folder: `${dataDir}\\7952987A\\saves-backup-1766000000` }),
        listed: true,
        detail: null,
      })
    },
    usableSaveFolder: (savesDir) =>
      Promise.resolve({
        code: 'usable',
        folder: savesDir.replace(/\\7952987A\\saves$/, ''),
        listed: false,
        detail: null,
      }),
    clearShaderCache: () => Promise.resolve(1234),
    nativeEngine: () => Promise.resolve(scenario.nativeEngine),
    texturesAhead: () => Promise.resolve(textures),
    startTextures: () => {
      textures = { ...textures, running: true, done: 34_000, of: 100_000, left: 600, why: null }
      texturesBus.emit(textures)
      return Promise.resolve()
    },
    pauseTextures: () => {
      textures = { ...textures, running: false, made: 5.4 * 1024 ** 3 }
      texturesBus.emit(textures)
      return Promise.resolve()
    },
    deleteTextures: () => {
      const { made } = textures
      textures = { ...textures, running: false, made: 0, ready: null, why: null }
      return Promise.resolve(made)
    },
    cardTextures: () => Promise.resolve(cardTextures),
    clearCardTextures: () => {
      const { bytes } = cardTextures
      cardTextures = { ...cardTextures, bytes: 0 }
      return Promise.resolve(bytes)
    },
    copyInfo: () => Promise.resolve('Sample diagnostics text.'),
    saveLogs: () => Promise.resolve({ path: 'C:\\Example\\Logs\\sample.zip', warning: null }),
    prepareReport: (_config, _diagnostic, crash) => Promise.resolve(sampleReport(crash)),
    sendReport: () => new Promise((resolve) => setTimeout(() => resolve(scenario.sent), 300)),
    saveReport: () => Promise.resolve('C:\\Example\\Logs\\mandy-report-1765000000.txt'),
    myReports: () => Promise.resolve(scenario.myReports.map((report) => ({ ...report }))),
    reportsBlocked: () => Promise.resolve(scenario.reportsBlocked),
    myReportsSeen: () => Promise.resolve(),
    writeBack: () => Promise.resolve({ kind: 'sent' }),
    openLogs: () => Promise.resolve(),
    openLink: () => Promise.resolve(),
    createShortcuts: () =>
      Promise.resolve([
        'C:\\Users\\Example\\Desktop\\Mandy.lnk',
        'C:\\Users\\Example\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Mandy.lnk',
      ]),
    selfInstallTarget: (dir) =>
      Promise.resolve({ dir: /\\mandy$/i.test(dir) ? dir : `${dir.replace(/\\$/, '')}\\Mandy`, freeBytes: 2 ** 40 }),
    selfInstall: () => Promise.resolve(),
    finishSelfInstall: () => Promise.resolve(null),
    dittoFound: () => Promise.resolve(false),
    playersNow: () => Promise.resolve(1_284),
    playtimeSeconds: () => Promise.resolve(played),
    resetPlaytime: () => {
      played = 0
      return Promise.resolve()
    },
    gameDisplays: () =>
      Promise.resolve([
        { id: '\\\\?\\DISPLAY#SAMPLE1', name: 'Sample 27', width: 2560, height: 1440, primary: true, number: 1 },
        { id: '\\\\?\\DISPLAY#SAMPLE2', name: '', width: 1920, height: 1080, primary: false, number: 2 },
      ]),
    fgTools: () => Promise.resolve(scenario.fgTools),
    recommend: () => Promise.resolve(null),
    prepareStatus: () => Promise.resolve({ state: scenario.prepareState }),
    // A browser tab has no foreground window to ask: the page's own focus.
    windowIsForeground: () => Promise.resolve(document.hasFocus()),
  }

  const events: Events = {
    onProcessStatus: listenStatus,
    onProcessLog: (h) => Promise.resolve(logBus.on(h)),
    onGameFilesProgress: (h) => Promise.resolve(filesBus.on(h)),
    onRuntimeProgress: (h) => Promise.resolve(runtimeBus.on(h)),
    onModProgress: (h) => Promise.resolve(modBus.on(h)),
    onUpdateProgress: (h) => Promise.resolve(updateBus.on(h)),
    onLauncherStats: (h) => Promise.resolve(statsBus.on(h)),
    onPlaytimeChanged: () => Promise.resolve(() => {}),
    onSelfInstallProgress: () => Promise.resolve(() => {}),
    onPcFixProgress: () => Promise.resolve(() => {}),
    onTexturesAhead: (h) => Promise.resolve(texturesBus.on(h)),
  }

  const window: WindowControls = {
    minimize: () => Promise.resolve(),
    restore: () => Promise.resolve(),
    toggleMaximize: () => Promise.resolve(),
    close: () => Promise.resolve(),
    startDragging: () => Promise.resolve(),
    isMaximized: () => Promise.resolve(false),
    isMinimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
    // In a browser tab (`pnpm dev:mock`) the page's own focus is the truth: there is no Tauri window to ask.
    isFocused: () => Promise.resolve(document.hasFocus()),
    onFocusChanged(h) {
      const onFocus = (): void => h(true)
      const onBlur = (): void => h(false)
      globalThis.addEventListener('focus', onFocus)
      globalThis.addEventListener('blur', onBlur)
      return Promise.resolve(() => {
        globalThis.removeEventListener('focus', onFocus)
        globalThis.removeEventListener('blur', onBlur)
      })
    },
    onFiles: () => Promise.resolve(() => {}),
  }

  const dialogs: Dialogs = {
    pickFolder: () => Promise.resolve('C:\\Example\\Picked'),
    pickFiles: () => Promise.resolve(['C:\\Example\\Picked\\sample.zip']),
  }

  return { commands, events, window, dialogs }
}
