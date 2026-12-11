import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open } from '@tauri-apps/plugin-dialog'
import { LANGUAGES, LOCALES, lang, pickLanguage, rememberLanguage, systemLanguage, t } from './i18n'
import heroScene from './assets/hero-scene.svg?raw'
import logoUrl from './assets/logo.png'
import {
  advancedEngineFields,
  advancedGroup,
  advancedGroups,
  advancedOverrideFields,
  autoCenterOptions,
  friendlyDescriptions,
  gameTabLaunchFields,
  gameTabPathKeys,
  graphicsTabFields,
  icons,
  isBinarySwitchDef,
  keybindGroups,
  launchFields,
  pathFields,
  postfxFields,
  promptStyleOptions,
  runtimeHighlights,
  segmentedTitleControls,
  settingsTabs,
  sprintModeOptions,
  upscalingTabFields,
  type LaunchFieldMeta,
  type SegmentedOption,
} from './controls'
import {
  applyThemeToDocument,
  buildThemeForPreset,
  contrastInkForHex,
  CORE_TOKEN_KEYS,
  detectActivePreset,
  formatCssTokensSnippet,
  getPreset,
  hasCustomTokenOverrides,
  isValidHex,
  normalizeHex,
  PALETTE_PRESETS,
  resolveEffectiveTokens,
  THEME_TOKENS,
} from './palette'
import type {
  AutoCenterMode,
  Bindings,
  BindingsPayload,
  Bootstrap,
  Config,
  Definition,
  GameFilesCheck,
  GameFilesProgress,
  Hardware,
  LauncherStats,
  LaunchOptions,
  LiveTelemetry,
  LogFilter,
  LogLine,
  Package,
  PathCheckState,
  Paths,
  PresetId,
  ProcessKind,
  ProcessStatus,
  PromptStyle,
  RuntimeProgress,
  SavedLogs,
  SaveSource,
  SetupCheck,
  SetupFact,
  SettingsTab,
  ShaderStats,
  SprintMode,
  StoredLogLine,
  Tab,
  UpdateInfo,
  UpdateProgress,
  Values,
} from './types'
import './theme.css'
import './style.css'
import './shell.css'

const TABS: { id: Tab; label: string; icon: string }[] = [
  { id: 'Play', label: t('Play'), icon: icons.play },
  { id: 'Setup', label: t('PC Setup'), icon: icons.setup },
  { id: 'Settings', label: t('Settings'), icon: icons.settings },
  { id: 'Console', label: t('Console'), icon: icons.console },
]

const TITLE_CASE: Values = {
  default: t('Auto'),
  borderless: t('Borderless'),
  windowed: t('Windowed'),
  dlss: 'DLSS',
  fsr: 'FSR',
  rcas: 'RCAS',
  cas: 'CAS',
  off: t('Off'),
  on: t('On'),
  boost: t('Boost'),
  hardware: t('Hardware'),
  quality: t('Quality'),
  balanced: t('Balanced'),
  performance: t('Perf'),
  'ultra performance': t('Ultra Perf'),
  '2x': '2×',
  '3x': '3×',
  '4x': '4×',
  low: t('Low'),
  medium: t('Medium'),
  high: t('High'),
  ultra: t('Ultra'),
  full: t('Full'),
}

const MAX_LOG_LINES = 8000
const app = document.querySelector<HTMLDivElement>('#app')!

/* Application State */
let boot: Bootstrap
let config: Config
let tab: Tab = 'Play'
let hardware: Hardware | undefined
let values: Values = {}
let definitions = new Map<string, Definition>()
let process: ProcessStatus | undefined
let starting = false
let stopping = false
let runtimeBusy = false
let runtimeLoading = false
let runtimeProgress: RuntimeProgress | undefined
let updateInfo: UpdateInfo | undefined
let updateChecking = false
let updateInstalling = false
let updateProgress: UpdateProgress | undefined
let updateDismissed = false
let packages: Package[] = []
let runtimesChecked = false
/** The automatic install of the runtimes this PC lacks was tried this session (autoInstallRuntimes). */
let autoRuntimesTried = false
let runtimeRequest = 0
let settingsRequest = 0
let configQueue: Promise<void> = Promise.resolve()
let settingsQueue: Promise<void> = Promise.resolve()
let pendingSettingWrites: Values = {}
let settingFlushTimer: number | undefined
let savingCount = 0
let saveFlashText = ''
let saveFlashTimer: number | undefined
let ready = false
let pathStates: Record<keyof Paths, PathCheckState> = {
  gameDir: { state: 'missing', detail: t('Checking…') },
  leonidaExe: { state: 'missing', detail: t('Checking…') },
  dataDir: { state: 'missing', detail: t('Checking…') },
  cacheDir: { state: 'missing', detail: t('Checking…') },
  bindings: { state: 'optional', detail: t('Optional') },
  shaderReplace: { state: 'optional', detail: t('Auto') },
}
let notice: { text: string; error: boolean } | undefined
let logLines: StoredLogLine[] = []
let logFilter: LogFilter = 'all'
let autoScroll = true
let search = ''
let settingsTab: SettingsTab = 'graphics'
let untestedOpen = false
let paletteOpen = false
let tokensOpen = false
let colorSaveTimer: number | undefined
let copyFeedbackTimer: number | undefined
let bindingsState: Bindings | undefined
let bindingsPath = ''
let bindingsExists = false
let bindingsLoading = false
let bindingsError: string | undefined
let bindingsSaveTimer: number | undefined
let capturingBind: { action: string; index: number | null } | null = null
let lookKeysOpen = false

/** The launcher's record of the last runs (stats.rs): the Pipelines card and the hero's lead line. */
let stats: LauncherStats = {}

let telemetry: LiveTelemetry = { startedAt: null, fps: null, frameMs: null }
let shaderStats: ShaderStats = { translated: null, total: null, cached: null, pipelines: null }
let shaderPipelineSum = 0

/* ============================================================================
 * Utilities
 * ============================================================================ */

/** Settings > Game: the Clear shader cache button waits for a second click (no dialog). */
let clearCacheArmed = false
/** Run in diagnostic mode was asked: the next PLAY (started at once) has device-removed data on. One run only. */
let diagnosticArmed = false
/** Copy my info / Save logs at work. */
let diagBusy: 'info' | 'logs' | null = null
let diagResult: { text: string; error: boolean } | null = null
let fileCheckRunning = false
let fileCheckProgress: GameFilesProgress | null = null
let fileCheckResult: GameFilesCheck | null = null
let fileCheckError: string | null = null

function el<T extends HTMLElement = HTMLElement>(id: string): T | null {
  return document.getElementById(id) as T | null
}

function esc(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  })[ch]!)
}

function displayToken(value: string): string {
  return TITLE_CASE[value] ?? value
}

function baseName(path: string): string {
  const clean = path.replace(/[\\/]+$/, '')
  return clean.split(/[\\/]/).pop() || clean
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1).replace(/\.0$/, '') + ' GiB'
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1).replace(/\.0$/, '') + ' MiB'
  if (bytes >= 1024) return Math.round(bytes / 1024) + ' KiB'
  return bytes + ' B'
}

function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000))
  const hours = Math.floor(totalSec / 3600)
  const mins = Math.floor((totalSec % 3600) / 60)
  const secs = totalSec % 60
  const pad = (n: number) => String(n).padStart(2, '0')
  return hours > 0 ? `${pad(hours)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`
}

function formatTimestamp(): string {
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

function compactGpuName(gpu: string | null | undefined): string {
  if (!gpu) return hardware ? t('No GPU reported') : t('Detecting…')
  return gpu
    .replace(/\bNVIDIA\s+GeForce\s+/i, '')
    .replace(/\bAMD\s+Radeon\s+/i, 'Radeon ')
    .replace(/\bIntel\(R\)\s+/i, 'Intel ')
    .replace(/\(TM\)|\(R\)/g, '')
    .replace(/\s+/g, ' ')
    .trim()
}

/** An RTX 20 or 30 card: the only ones without DLSS Frame Generation of their own, where MFG-Unlocker is
 *  worth having (RTX 40 does 2x by itself, RTX 50 has multi frame generation; at this game's frame rates the
 *  unlocker's 3x/4x only adds latency there). */
function isRtx20or30(): boolean {
  return !!hardware?.gpu && /rtx\s*(20|30)\d0/i.test(hardware.gpu)
}

/** Once per PC: MFG-Unlocker on for an RTX 20/30, off for every other card (the player's own choice after that
 *  is kept: the decision is remembered in local storage). */
function applyMfgDefault(): void {
  if (!hardware?.gpu) return
  try {
    if (window.localStorage.getItem('mfgDefaultApplied') === '1') return
    window.localStorage.setItem('mfgDefaultApplied', '1')
  } catch {
    return
  }
  const want = isRtx20or30()
  if (config.launch.useMfgUnlocker !== want) setLaunchOptionValue('useMfgUnlocker', want)
}

function isNvidiaGpu(): boolean {
  return !hardware?.gpu || /nvidia|geforce|rtx|gtx/i.test(hardware.gpu)
}

function leonidaRootDir(): string {
  return config.paths.leonidaExe.replace(/[\\/][^\\/]+$/, '')
}

function isBusyProcess(): boolean {
  return starting || !!process?.active
}

function settingValue(key: string): string {
  return pendingSettingWrites[key] ?? values[key] ?? 'default'
}

function isTitleModified(key: string): boolean {
  return settingValue(key) !== 'default'
}

function isLaunchModified(key: keyof LaunchOptions): boolean {
  return config.launch[key] !== boot.defaultLaunch[key]
}

function isFieldModified(key: string): boolean {
  if (key === 'resolution') return config.launch.resolution !== boot.defaultLaunch.resolution
  const def = definitions.get(key)
  if (def && !def.launchOnly) return isTitleModified(key)
  return isLaunchModified(key as keyof LaunchOptions)
}

function dlssFgStackState(): {
  checked: boolean
  dlssReady: boolean
  streamlineReady: boolean
  mfgReady: boolean
  missingIds: string[]
} {
  if (!runtimesChecked || packages.length === 0) {
    return { checked: false, dlssReady: false, streamlineReady: false, mfgReady: false, missingIds: [] }
  }
  const ok = (id: string) => {
    const p = packages.find(pkg => pkg.id === id)
    return !!p && p.status !== 'Missing'
  }
  const dlssReady = ok('dlss')
  const streamlineReady = ok('streamline')
  const mfgReady = ok('mfg')
  const missingIds: string[] = []
  if (!dlssReady) missingIds.push('dlss')
  if (!streamlineReady) missingIds.push('streamline')
  if (!mfgReady) missingIds.push('mfg')
  return { checked: true, dlssReady, streamlineReady, mfgReady, missingIds }
}

/** Contextual dimming rules inspired by Downhill Revived (`when` + `offHint`). */
function getFieldDimState(key: string): { disabled: boolean; offHint?: string } {
  const up = settingValue('upscaler')
  const fg = settingValue('frame_generation')
  const fgOff = fg === 'default' || fg === 'off'
  const gen = settingValue('frame_generator')

  if (key === 'upscaler_mode' || key === 'upscaler_sharpening') {
    if (up === 'off') return { disabled: true, offHint: t('Only when Upscaler is enabled.') }
  }
  if (key === 'dlssPreset' || key === 'ray_reconstruction' || key === 'dlssInt8') {
    if (up === 'off' || up === 'fsr') {
      return { disabled: true, offHint: t('Only when Upscaler is set to DLSS or Auto.') }
    }
  }
  if (key === 'upscaler_sharpener') {
    if (up === 'off' || up === 'fsr') {
      return { disabled: true, offHint: t('Only when Upscaler is set to DLSS or Auto (FSR uses built-in RCAS).') }
    }
    const sharp = settingValue('upscaler_sharpening')
    if (sharp === 'off') {
      return { disabled: true, offHint: t('Turn on Upscaler Sharpening above to choose RCAS or CAS.') }
    }
  }
  if (key === 'frame_generator') {
    if (fgOff) return { disabled: true, offHint: t('Turn on Frame Generation above to choose DLSS or FSR.') }
  }
  if (key === 'useMfgUnlocker') {
    if (fgOff) return { disabled: true, offHint: t('Turn on Frame Generation above to use MFG-Unlocker.') }
    if (gen === 'fsr') return { disabled: true, offHint: t('Only used with DLSS Frame Generation.') }
  }
  return { disabled: false }
}

/* ============================================================================
 * Notices & Instant Auto-Save Persistence
 * ============================================================================ */

function setNotice(text?: unknown, error = false): void {
  notice = text === undefined || text === '' ? undefined : { text: String(text), error }
  renderNotice()
}

function renderNotice(): void {
  const host = el('notice')
  if (!host) return
  if (!notice) {
    host.hidden = true
    return
  }
  host.hidden = false
  host.classList.toggle('error', notice.error)
  host.innerHTML = `<span>${esc(notice.text)}</span>
    <button type="button" class="notice-close" data-action="dismiss-notice" aria-label="${esc(t('Dismiss notice'))}">${icons.close}</button>`
}

function flashSaved(label: string): void {
  saveFlashText = label
  window.clearTimeout(saveFlashTimer)
  updateSyncPill()
  saveFlashTimer = window.setTimeout(() => {
    saveFlashText = ''
    updateSyncPill()
  }, 2400)
}

function updateSyncPill(): void {
  const pill = el('settings-sync-pill')
  if (!pill) return
  if (savingCount > 0) {
    pill.classList.add('is-busy')
    pill.innerHTML = `<span class="dot live"></span><span>${esc(t('Saving…'))}</span>`
  } else if (saveFlashText) {
    pill.classList.remove('is-busy')
    pill.innerHTML = `<span class="dot ok"></span><span>${esc(saveFlashText)}</span>`
  } else {
    pill.classList.remove('is-busy')
    pill.innerHTML = `<span class="dot ok"></span><span>${esc(t('Auto-saved'))}</span>`
  }
  pill.classList.toggle('is-flash', savingCount === 0 && !!saveFlashText)
  pill.title = t('Changes save automatically')
}

function saveConfig(flashLabel?: string): Promise<void> {
  const snapshot = structuredClone(config)
  savingCount++
  updateSyncPill()
  const write = configQueue.then(() => invoke<void>('save_config', { config: snapshot }))
  configQueue = write
    .then(() => {
      if (flashLabel) flashSaved(t('Saved · {what}', { what: flashLabel }))
    })
    .catch(error => setNotice(error, true))
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    })
  return write
}

function flushSettingWrites(flashLabel?: string): Promise<void> {
  window.clearTimeout(settingFlushTimer)
  settingFlushTimer = undefined
  const batch = { ...pendingSettingWrites }
  const keys = Object.keys(batch)
  if (!keys.length) return settingsQueue
  pendingSettingWrites = {}

  if (!config.paths.dataDir) {
    setNotice(t('Configure Data Directory in Settings → Game & Paths to save settings.ini.'), true)
    return Promise.resolve()
  }

  savingCount++
  settingsRequest++
  updateSyncPill()
  const dataDir = config.paths.dataDir
  const write = settingsQueue.then(() => invoke<Values>('save_settings', { dataDir, changes: batch }))
  settingsQueue = write
    .then(result => {
      values = result
      if (flashLabel) flashSaved(t('Saved · {what}', { what: flashLabel }))
    })
    .catch(error => {
      setNotice(error, true)
      void refreshSettings()
    })
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    })
  return settingsQueue
}

function saveTitleSetting(key: string, nextValue: string, label?: string, debounceMs = 0): void {
  if (nextValue === 'default') delete values[key]
  else values[key] = nextValue
  pendingSettingWrites[key] = nextValue

  const defLabel = definitions.get(key)?.label
  const readable = label ?? (defLabel ? t(defLabel) : key)
  const valLabel = nextValue === 'default' ? t('Auto') : formatChoiceLabel(nextValue)
  const flashMsg = `${readable}: ${valLabel}`

  if (debounceMs > 0) {
    window.clearTimeout(settingFlushTimer)
    settingFlushTimer = window.setTimeout(() => {
      void flushSettingWrites(flashMsg)
    }, debounceMs)
  } else {
    void flushSettingWrites(flashMsg)
  }
}

function scheduleColorSave(): void {
  window.clearTimeout(colorSaveTimer)
  colorSaveTimer = window.setTimeout(() => {
    void saveConfig().catch(() => undefined)
  }, 220)
}

/* ============================================================================
 * Live Process Log Parsing (FPS & Shader Prep Counters)
 * ============================================================================ */

function resetLiveMetrics(kind: ProcessKind): void {
  telemetry = { startedAt: Date.now(), fps: null, frameMs: null }
  if (kind === 'shaders') {
    shaderStats = { translated: null, total: null, cached: null, pipelines: null }
    shaderPipelineSum = 0
  }
}

function ingestLogMetrics(line: LogLine): void {
  const text = line.text
  if (process?.active && process.kind === 'play') {
    const fpsMatch = text.match(/\b(\d+(?:\.\d+)?)\s*fps(?:,\s*(\d+(?:\.\d+)?)\s*ms\/frame)?/i)
    if (fpsMatch) {
      const fps = Number.parseFloat(fpsMatch[1])
      if (Number.isFinite(fps)) telemetry.fps = fps
      if (fpsMatch[2]) {
        const ms = Number.parseFloat(fpsMatch[2])
        if (Number.isFinite(ms)) telemetry.frameMs = ms
      }
      updateHeroLiveReadout()
      updateTopbarLiveChip()
    }
  }

  if (process?.active && process.kind === 'shaders') {
    let changed = false
    const prog = text.match(/PROGRESS\s+(\d+)\/(\d+)/i)
    if (prog) {
      shaderStats.translated = Number.parseInt(prog[1], 10)
      shaderStats.total = Number.parseInt(prog[2], 10)
      changed = true
    }
    const progs = text.match(/programs\s+(\d+)\s+translated\s+of\s+(\d+)/i)
    if (progs) {
      shaderStats.translated = Number.parseInt(progs[1], 10)
      shaderStats.total = Number.parseInt(progs[2], 10)
      changed = true
    }
    const cachedKv = text.match(/(?:cached|cache\s*hits?)[=:\s]+(\d+)/i)
    if (cachedKv) {
      shaderStats.cached = Number.parseInt(cachedKv[1], 10)
      changed = true
    } else {
      const dups = text.match(/containers\s+\d+\s+\((\d+)\s+duplicates?\s+skipped\)/i)
      if (dups) {
        shaderStats.cached = Number.parseInt(dups[1], 10)
        changed = true
      }
    }
    const pipeKv = text.match(/pipelines[=:\s]+(\d+)/i)
    if (pipeKv) {
      shaderStats.pipelines = Number.parseInt(pipeKv[1], 10)
      changed = true
    } else {
      const dxilPipe = text.match(/(\d+)\s+pipelines\b/i)
      if (dxilPipe) {
        shaderPipelineSum += Number.parseInt(dxilPipe[1], 10)
        shaderStats.pipelines = shaderPipelineSum
        changed = true
      }
    }
    if (changed) updateShaderDrawer()
  }
}

/* ============================================================================
 * Chrome, Navigation & Live Indicator Updates
 * ============================================================================ */

function getPageTitleHtml(): string {
  if (tab === 'Setup') return t('PC <b>Setup</b>')
  if (tab !== 'Play') return esc(TABS.find(item => item.id === tab)?.label ?? tab)
  if (precompilePhase()) return esc(t('Preparing the game'))
  if (process?.active && process.kind === 'play') return t('Playing <b>GTA VI</b>')
  if (process?.active && process.kind === 'shaders') return t('Preparing <b>shaders</b>')
  if (!ready) return t('Set up <b>Mandy</b>')
  return t('Ready to <b>play</b>')
}

function getTopbarSubtitle(): string {
  switch (tab) {
    case 'Play':
      return ready
        ? t('Mandy v{version} · Quick settings save automatically and apply when the game starts.', {
            version: boot?.appVersion ?? '',
          })
        : t('One step: show Mandy where the game is. Everything else is set up for you.')
    case 'Setup': {
      if (!setupChecks.length) return t('Checks your PC for the usual causes of crashes and low FPS, and fixes them in one click.')
      const problems = setupProblems().length
      const okCount = setupChecks.filter(c => c.status === 'ok').length
      return [
        t('{ok} / {all} in order', { ok: okCount, all: setupChecks.length }),
        problems ? t('{n} to fix', { n: problems }) : '',
        t('nothing changes until you press a button'),
      ]
        .filter(Boolean)
        .join(' · ')
    }
    case 'Settings':
      return t('Synced with settings.ini and the launcher config. Changes save automatically and apply the next time the game starts.')
    case 'Runtimes': {
      const verified = packages.filter(p => p.status === 'Verified').length
      return runtimesChecked
        ? t('{verified} / {total} verified · SHA-256', { verified, total: packages.length })
        : t('Signed runtimes & MFG-Unlocker')
    }
    case 'Console':
      return t('{n} lines captured', { n: logLines.length.toLocaleString() })
  }
}

function updateTopbarLiveChip(): void {
  const chip = el('topbar-live-chip')
  if (!chip) return
  if (process?.active) {
    chip.hidden = false
    const label = el('topbar-live-label')
    if (label) {
      if (process.kind === 'play') {
        const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
        const fpsPart = telemetry.fps != null ? ` · ${telemetry.fps.toFixed(0)} FPS` : ''
        label.textContent = t('Running {elapsed}', { elapsed }) + fpsPart
      } else if (process.kind === 'shaders') {
        const pct =
          process.done != null && process.total != null && process.total > 0
            ? ` ${Math.round((Math.min(process.done, process.total) / process.total) * 100)}%`
            : ''
        label.textContent = t('Shaders') + pct
      } else {
        label.textContent = t('NV Profile…')
      }
    }
  } else if (runtimeBusy) {
    chip.hidden = false
    const label = el('topbar-live-label')
    if (label) {
      label.textContent = runtimeProgress?.message
        ? t('Installing · {what}', { what: runtimeProgress.message })
        : t('Installing runtimes…')
    }
  } else {
    chip.hidden = true
  }
}

function updatePaletteTrigger(): void {
  const active = detectActivePreset(config.theme)
  const custom = hasCustomTokenOverrides(config.theme)
  const preset = getPreset(active)
  const resolved = resolveEffectiveTokens(config.theme)
  const nameEl = el('palette-trigger-name')
  const swatchesEl = el('palette-trigger-swatches')
  if (nameEl) nameEl.textContent = custom ? t('{name} (Custom)', { name: preset.name }) : preset.name
  if (swatchesEl) {
    swatchesEl.innerHTML = [resolved.bg, resolved.surface, resolved.accent]
      .map(c => `<span class="swatch-dot" style="background:${c}"></span>`)
      .join('')
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>('.theme-chip[data-preset]')) {
    btn.setAttribute('aria-pressed', String(btn.dataset.preset === active && !custom))
  }
}

function updateChrome(): void {
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-tab]')) {
    const selected = btn.dataset.tab === tab
    btn.setAttribute('aria-selected', String(selected))
    btn.tabIndex = selected ? 0 : -1
  }

  const runtimesBadge = el('nav-badge-runtimes')
  if (runtimesBadge) {
    const missing = packages.filter(p => p.status !== 'Verified').length
    if (!runtimesChecked || packages.length === 0 || missing === 0) {
      runtimesBadge.hidden = true
    } else {
      runtimesBadge.hidden = false
      runtimesBadge.textContent = String(missing)
    }
  }

  const consoleDot = el('nav-dot-console')
  if (consoleDot) consoleDot.hidden = !process?.active

  const diagMark = el('rail-diag')
  if (diagMark) diagMark.hidden = !diagnosticOn()

  const statusDot = el('rail-status-dot')
  const statusText = el('rail-status-text')
  if (statusDot && statusText) {
    statusDot.className = 'dot'
    if (stopping) {
      statusDot.classList.add('warn')
      statusText.textContent = t('Stopping…')
    } else if (process?.active) {
      statusDot.classList.add('live')
      const note = /^@note (.+)$/.exec(process.message?.trim() ?? '')
      if (process.kind === 'play' && note) {
        // The first start's own line (process.rs first_start_note), as the game wrote it.
        statusText.textContent = note[1]
      } else if (process.kind === 'play') {
        const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
        statusText.textContent = t('Running · {elapsed}', { elapsed })
      } else if (process.kind === 'shaders') {
        const pct =
          process.done != null && process.total != null && process.total > 0
            ? ` · ${Math.round((Math.min(process.done, process.total) / process.total) * 100)}%`
            : ''
        statusText.textContent = t('Shaders') + pct
      } else {
        statusText.textContent = t('NV Profile…')
      }
    } else if (starting) {
      statusDot.classList.add('live')
      statusText.textContent = t('Starting…')
    } else if (updateInstalling) {
      statusDot.classList.add('live')
      statusText.textContent = t('Updating…')
    } else if (runtimeBusy) {
      statusDot.classList.add('live')
      statusText.textContent = t('Installing…')
    } else if (process?.failed) {
      statusDot.classList.add('danger')
      statusText.textContent = t('Last run failed')
    } else if (ready) {
      statusDot.classList.add('ok')
      statusText.textContent = t('Ready to play')
    } else {
      statusDot.classList.add('warn')
      statusText.textContent = t('Setup required')
    }
  }

  const titleEl = el('topbar-title')
  const metaEl = el('topbar-meta')
  if (titleEl) titleEl.innerHTML = getPageTitleHtml()
  if (metaEl) metaEl.textContent = getTopbarSubtitle()
  const heroTitle = el('hero-title')
  if (heroTitle) heroTitle.innerHTML = getPageTitleHtml()
  updatePlayHero()
  updateSettingsTabCounts()
  updateTopbarLiveChip()
  updatePaletteTrigger()

  const quickLaunch = el<HTMLButtonElement>('topbar-launch')
  if (quickLaunch) {
    const isRunning = !!process?.active
    const label = isRunning
      ? stopping
        ? process?.kind === 'play' ? t('Stopping…') : t('Canceling…')
        : process?.kind === 'play' ? t('Stop') : t('Cancel')
      : starting
        ? t('Starting…')
        : t('Play')
    quickLaunch.innerHTML = `${isRunning ? icons.stop : icons.play}<span>${esc(label)}</span>`
    quickLaunch.classList.toggle('is-running', isRunning)
    quickLaunch.disabled =
      stopping || starting || runtimeBusy || updateInstalling || (!isRunning && (!ready || recommendBusy))
    quickLaunch.title = !isRunning && !ready ? t('Finish setup on the Play page first') : ''
  }

  updateHeroButtons()
  updateShaderDrawer()
  updateSyncPill()
  drawUpdateUi()

  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-process]')) {
    btn.disabled = isBusyProcess() || runtimeBusy || updateInstalling || !config.paths.leonidaExe
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-runtime]')) {
    btn.disabled = isBusyProcess() || runtimeBusy || updateInstalling || btn.dataset.unavailable === 'true'
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-action="install-dlss-fg"]')) {
    btn.disabled = isBusyProcess() || runtimeBusy || updateInstalling || !config.paths.leonidaExe
  }
}

/* ============================================================================
 * Shared Control Renderers (Clean Flat Hairline Rows)
 * ============================================================================ */

function formatChoiceLabel(value: string): string {
  if (TITLE_CASE[value]) return TITLE_CASE[value]
  if (/^\d+x\d+$/.test(value)) return value.replace('x', '×')
  return t(value.charAt(0).toUpperCase() + value.slice(1))
}

function renderSegmentedHtml(
  kind: 'setting' | 'option',
  key: string,
  current: string,
  options: SegmentedOption[],
  disabled = false,
): string {
  return `<div class="segmented" role="radiogroup" aria-label="${esc(key)}">${options
    .map(opt => {
      const pressed = opt.matches ? opt.matches.includes(current) : current === opt.value
      return `<button type="button" class="seg-btn" data-seg-kind="${kind}" data-seg-key="${esc(key)}" data-seg-value="${esc(opt.value)}" aria-pressed="${pressed}"${disabled ? ' disabled' : ''}>${esc(opt.label)}</button>`
    })
    .join('')}</div>`
}

function formatSliderReadout(
  key: string,
  val: string,
): { text: string; isDefault: boolean; index: number; min: number; max: number; pct: number } {
  if (key === 'upscaler_sharpening') {
    const steps = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1']
    if (val === 'default') return { text: t('Auto (0.2)'), isDefault: true, index: 2, min: 0, max: 10, pct: 20 }
    if (val === 'off') return { text: t('Off'), isDefault: false, index: 0, min: 0, max: 10, pct: 0 }
    const idx = Math.max(0, steps.indexOf(val))
    const numeric = Number.parseFloat(val)
    return {
      text: Number.isFinite(numeric) ? numeric.toFixed(1) : val,
      isDefault: false,
      index: idx,
      min: 0,
      max: 10,
      pct: (idx / 10) * 100,
    }
  }
  if (val === 'default') {
    return { text: t('Auto (2.40)'), isDefault: true, index: 15, min: 0, max: 30, pct: 50 }
  }
  const num = Number.parseInt(val, 10)
  const clamped = Number.isFinite(num) ? Math.min(30, Math.max(0, num)) : 15
  const gammaVal = (clamped * 0.0533 + 1.6).toFixed(2)
  return {
    text: `${clamped} · ${gammaVal}γ`,
    isDefault: false,
    index: clamped,
    min: 0,
    max: 30,
    pct: (clamped / 30) * 100,
  }
}

function renderResolutionSelectHtml(id: string): string {
  const resDef = definitions.get('resolution')
  const choices = resDef?.choices ?? ['1280x720', '1600x900', '1920x1080', '2560x1440', '3840x2160']
  const current = config.launch.resolution
  const opts: [string, string][] = [
    ['default', t('Auto (Desktop)')],
    ...choices.map(c => [c, formatChoiceLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-option="resolution">
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

function renderUpscalerModeSelectHtml(id: string, disabled = false): string {
  const def = definitions.get('upscaler_mode')
  const choices = def?.choices ?? ['quality', 'balanced', 'performance', 'ultra performance']
  const current = settingValue('upscaler_mode')
  const opts: [string, string][] = [
    ['default', t('Auto')],
    ...choices.map(c => [c, formatChoiceLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-setting="upscaler_mode"${disabled ? ' disabled' : ''}>
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

/* ============================================================================
 * PLAY VIEW (First-Run 2-Step Setup OR Ready Quick-Launch + Quick Graphics)
 * ============================================================================ */

// The Play/Stop button lives in the footer (updateChrome); the Play page only shows live stats.
function updateHeroButtons(): void {
  updateHeroLiveReadout()
}

function updateHeroLiveReadout(): void {
  const box = el('hero-telemetry')
  if (!box) return
  const show = !!process?.active && process.kind === 'play' && !precompilePhase()
  box.hidden = !show
  if (!show) return

  const elapsedEl = el('telemetry-elapsed')
  const fpsEl = el('telemetry-fps')
  const msEl = el('telemetry-ms')
  if (elapsedEl) {
    elapsedEl.textContent = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
  }
  if (fpsEl) {
    fpsEl.innerHTML = telemetry.fps != null ? `${telemetry.fps.toFixed(1)}<small>fps</small>` : '—'
  }
  if (msEl) {
    msEl.innerHTML = telemetry.frameMs != null ? `${telemetry.frameMs.toFixed(1)}<small>ms</small>` : '—'
  }
}

/** "about 5 min" / "about 40 s" for the seconds left the precompile announces. */
function leftText(seconds: number): string {
  if (seconds >= 3600) return t('about {n} h {m} min', { n: Math.floor(seconds / 3600), m: Math.floor((seconds % 3600) / 60) })
  if (seconds >= 60) return t('about {n} min', { n: Math.ceil(seconds / 60) })
  return t('about {n} s', { n: Math.max(1, seconds) })
}

/** The precompile before the game (PLAY): process.message is "@pipelines <seconds left>" or "@shaders <seconds
 *  left>" while leonida.exe writes its "@progress" lines (process.rs precompile_progress). */
function precompilePhase(): { phase: 'pipelines' | 'shaders'; left: number } | null {
  if (!process?.active || process.kind !== 'play' || process.done == null || !process.total) return null
  const m = /^@(pipelines|shaders) (\d+)$/.exec(process.message.trim())
  return m ? { phase: m[1] as 'pipelines' | 'shaders', left: Number(m[2]) } : null
}

function updateShaderDrawer(): void {
  const drawer = el('shader-drawer')
  if (!drawer) return
  const precompile = precompilePhase()
  const show = !!process?.active && (process.kind === 'shaders' || precompile != null)
  drawer.hidden = !show
  if (!show || !process) return
  const titleEl = el('shader-title')
  const countersEl = el('shader-counters')
  if (titleEl) titleEl.textContent = precompile ? t('Preparing the game') : t('Preparing Shaders')
  if (countersEl) countersEl.hidden = precompile != null
  if (precompile) {
    const done = process.done ?? 0
    const total = process.total ?? 1
    const pct = Math.min(100, Math.floor((done / total) * 100))
    const msgEl = el('shader-msg')
    if (msgEl) {
      msgEl.textContent =
        precompile.phase === 'pipelines'
          ? t('Pipelines · {done} / {total}', { done: formatCount(done), total: formatCount(total) })
          : t('Translating the shaders')
    }
    const leftEl = el('shader-left')
    if (leftEl) leftEl.textContent = precompile.left > 0 ? t('{left} left', { left: leftText(precompile.left) }) : ''
    const pctEl = el('shader-pct')
    if (pctEl) pctEl.textContent = `${pct}%`
    const track = el('shader-track')
    const fill = el('shader-fill')
    if (track && fill) {
      track.classList.remove('indeterminate')
      fill.style.width = `${pct}%`
    }
    const cancelBtn = el<HTMLButtonElement>('shader-cancel')
    if (cancelBtn) cancelBtn.disabled = stopping
    return
  }

  const msgEl = el('shader-msg')
  const leftEl = el('shader-left')
  if (leftEl) leftEl.textContent = ''
  const pctEl = el('shader-pct')
  const track = el('shader-track')
  const fill = el('shader-fill')
  const cTrans = el('shader-c-translated')
  const cCached = el('shader-c-cached')
  const cPipes = el('shader-c-pipelines')
  const cElapsed = el('shader-c-elapsed')
  const cancelBtn = el<HTMLButtonElement>('shader-cancel')

  const done = process.done ?? shaderStats.translated
  const total = process.total ?? shaderStats.total
  const hasDeterminate = done != null && total != null && total > 0
  const pct = hasDeterminate ? Math.min(100, Math.round((Math.min(done, total) / total) * 100)) : null

  if (msgEl) {
    if (hasDeterminate) {
      msgEl.textContent = t('Translating shaders · {done} / {total}', {
        done: done.toLocaleString(),
        total: total.toLocaleString(),
      })
    } else if (!process.message || /^preparing shaders$/i.test(process.message.trim()) || /^starting/i.test(process.message.trim())) {
      msgEl.textContent = t('Scanning game shader archives (~1–2 min on first pass)…')
    } else {
      msgEl.textContent = process.message
    }
  }
  if (cancelBtn) cancelBtn.disabled = stopping

  if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
  if (track && fill) {
    track.classList.toggle('indeterminate', !hasDeterminate)
    fill.style.width = pct != null ? `${pct}%` : '34%'
  }

  if (cTrans) {
    cTrans.textContent =
      done != null && total != null ? `${done.toLocaleString()} / ${total.toLocaleString()}` : done != null ? done.toLocaleString() : '—'
  }
  if (cCached) cCached.textContent = shaderStats.cached != null ? shaderStats.cached.toLocaleString() : '—'
  if (cPipes) cPipes.textContent = shaderStats.pipelines != null ? shaderStats.pipelines.toLocaleString() : '—'
  if (cElapsed) {
    cElapsed.textContent = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
  }
}

function renderFirstRunSetup(): string {
  const step1Done = pathStates.gameDir.state === 'ok'
  const step2Done = pathStates.leonidaExe.state === 'ok'
  const extraIssue =
    pathStates.dataDir.state !== 'ok'
      ? t('Data directory: {detail}', { detail: pathStates.dataDir.detail })
      : pathStates.cacheDir.state !== 'ok'
        ? t('Cache directory: {detail}', { detail: pathStates.cacheDir.detail })
        : ''

  return `
    <section class="onboarding-card" aria-label="${esc(t('First-time setup'))}">
      <ol class="setup-steps">
        <li class="setup-step ${step1Done ? 'done' : 'now'}">
          <span class="step-num">${step1Done ? icons.check : '1'}</span>
          <div class="step-copy">
            <strong>${esc(t('Choose your game folder'))}</strong>
            <small class="${pathStates.gameDir.state === 'error' ? 'bad' : ''}">${esc(
              step1Done ? config.paths.gameDir : pathStates.gameDir.state === 'error' ? pathStates.gameDir.detail : t('Folder containing game_scarlett_master.exe'),
            )}</small>
          </div>
          <button type="button" class="btn ${step1Done ? 'sm' : 'primary sm'}" data-pick="gameDir">
            ${icons.folder}<span>${esc(step1Done ? t('Change') : t('Choose Folder'))}</span>
          </button>
        </li>
        ${
          // The runtime (leonida.exe) comes with Mandy and its updates: asked of the player only when it is missing.
          step2Done
            ? ''
            : `<li class="setup-step ${step1Done ? 'now' : ''}">
          <span class="step-num">2</span>
          <div class="step-copy">
            <strong>${esc(t("Mandy's game files are missing"))}</strong>
            <small class="bad">${esc(pathStates.leonidaExe.state === 'error' ? pathStates.leonidaExe.detail : t('Reinstall Mandy, or let it update.'))}</small>
          </div>
        </li>`
        }
      </ol>
      ${
        extraIssue
          ? `<div class="setup-extra-issue">
              <span class="dot warn"></span>
              <span>${esc(extraIssue)}</span>
              <button type="button" class="link-btn" data-jump-settings="game">${esc(t('Fix in Game & Paths'))}</button>
            </div>`
          : ''
      }
    </section>`
}

function renderMfgBannerOnPlay(): string {
  // Only an RTX 20/30 has a use for MFG-Unlocker (isRtx20or30): every other card sees no banner for it.
  if (!isNvidiaGpu() || !isRtx20or30()) return ''
  const stack = dlssFgStackState()
  const fgVal = settingValue('frame_generation')
  const fgActive = fgVal !== 'default' && fgVal !== 'off'
  const genVal = settingValue('frame_generator')
  const usingDlssFg = fgActive && genVal !== 'fsr'

  if (!stack.checked) return ''

  if (stack.streamlineReady && stack.mfgReady) {
    const enabled = config.launch.useMfgUnlocker
    return `
      <div class="mfg-inline-bar">
        <div class="mfg-inline-info">
          <span class="dot ${enabled ? 'ok' : 'hollow'}"></span>
          <span>
            <strong>${esc(t('MFG-Unlocker v1.7.3'))}</strong>
            <span class="mfg-inline-sub">${
              enabled
                ? usingDlssFg
                  ? esc(t('Active · DLSS Frame Gen unlocked for RTX 20/30'))
                  : esc(t('Ready · unlocks DLSS Frame Gen (2×–4×) on RTX 20/30'))
                : esc(t('Installed but turned off'))
            }</span>
          </span>
        </div>
        <div class="mfg-inline-actions">
          ${
            !usingDlssFg
              ? `<button type="button" class="btn sm" data-action="apply-best-preset">${esc(t('Enable DLSS FG 2×'))}</button>`
              : ''
          }
          <label class="switch" title="${esc(t('Toggle built-in MFG-Unlocker'))}">
            <input type="checkbox" data-option="useMfgUnlocker"${enabled ? ' checked' : ''}>
            <span class="switch-track"></span>
          </label>
        </div>
      </div>`
  }

  return `
    <div class="mfg-inline-bar is-missing">
      <div class="mfg-inline-info">
        <span class="dot warn"></span>
        <span>
          <strong>${esc(t('Unlock Native DLSS Frame Generation'))}</strong>
          <span class="mfg-inline-sub">${esc(t('Install Streamline + built-in MFG-Unlocker (RTX 20/30) — much cleaner than FSR FG.'))}</span>
        </span>
      </div>
      <div class="mfg-inline-actions">
        <button type="button" class="btn sm primary" data-action="install-dlss-fg">
          ${icons.download}<span>${esc(t('Install & Unlock'))}</span>
        </button>
      </div>
    </div>`
}

function renderQuickGraphicsInner(): string {
  const up = settingValue('upscaler')
  const fg = settingValue('frame_generation')
  const fgOff = fg === 'default' || fg === 'off'
  const gen = settingValue('frame_generator')

  const row = (label: string, hint: string, control: string): string => `
      <div class="quick-item">
        <div class="quick-copy">
          <span class="quick-label">${esc(label)}</span>
          <small class="quick-hint">${esc(hint)}</small>
        </div>
        <div class="quick-pair">${control}</div>
      </div>`

  return `
    <div class="quick-grid">
      ${row(
        t('Console profile'),
        t('Which Xbox the game runs as. Series S asks less of the GPU.'),
        renderSegmentedHtml('option', 'console', config.launch.console, [
          { value: 'series-s', label: 'Series S' },
          { value: 'series-x', label: 'Series X' },
        ]),
      )}
      ${row(t('Resolution'), t('Size of the game window.'), renderResolutionSelectHtml('quick-resolution'))}
      ${row(
        t('Upscaler'),
        t('Draws at a lower resolution and upscales the picture.'),
        renderSegmentedHtml('setting', 'upscaler', up, segmentedTitleControls.upscaler) +
          renderUpscalerModeSelectHtml('quick-upscaler-mode', up === 'off'),
      )}
      ${row(
        t('Frame generation'),
        t('Inserts generated frames between rendered ones.'),
        renderSegmentedHtml('setting', 'frame_generation', fg, segmentedTitleControls.frame_generation) +
          renderSegmentedHtml('setting', 'frame_generator', gen, segmentedTitleControls.frame_generator, fgOff),
      )}
      ${row(
        t('FPS cap'),
        t('Highest frame rate the game runs at.'),
        renderSegmentedHtml('setting', 'frame_rate', settingValue('frame_rate'), segmentedTitleControls.frame_rate),
      )}
    </div>
    ${renderMfgBannerOnPlay()}
    ${renderFgToolsOnPlay()}
    ${renderRecommendOnPlay()}`
}

/** `leonida recommend`: the settings that work best on this PC beside what is set now. */
interface RecommendLine {
  key: string
  launcher_option: string | null
  current: string
  proposed: string
  change: boolean
  reason: string
}
interface RecommendReport {
  new_install: boolean
  answer: string | null
  settings: RecommendLine[]
  changes: number
  hardware: { summary: string }
}
let recommendReport: RecommendReport | null = null
let recommendBusy = false

async function refreshRecommend(): Promise<void> {
  if (!config.paths.leonidaExe || !config.paths.gameDir) return
  try {
    recommendReport = await invoke<RecommendReport | null>('recommend', { config, action: 'read' })
  } catch {
    recommendReport = null
  }
  if (tab === 'Play') updateQuickGraphics()
}

/** The launcher's own options among the proposed lines (console, budgets): the launcher passes them on the command
 * line, which wins over the settings file, so they are set here too. */
function applyRecommendedLauncherOptions(lines: RecommendLine[]): void {
  for (const line of lines) {
    if (!line.change || !line.launcher_option) continue
    if (line.launcher_option === 'console') setLaunchOptionValue('console', line.proposed)
    else if (line.launcher_option === 'stream_budget' || line.launcher_option === 'card_budget') {
      const mb = Number.parseInt(line.proposed, 10)
      setLaunchOptionValue(line.launcher_option === 'stream_budget' ? 'streamBudget' : 'cardBudget', Number.isFinite(mb) ? mb : null)
    }
  }
}

async function answerRecommend(action: 'apply' | 'decline'): Promise<void> {
  // A running game writes its settings file back when it quits: the answer waits for it to end (or to start).
  // PLAY in turn waits for the answer (launchProcess), so the game does not read a file being written.
  if (recommendBusy || !recommendReport || isBusyProcess()) return
  recommendBusy = true
  if (tab === 'Play') updateQuickGraphics()
  else updateChrome()
  const lines = recommendReport.settings
  try {
    const report = await invoke<RecommendReport | null>('recommend', { config, action })
    if (action === 'apply') applyRecommendedLauncherOptions(lines)
    recommendReport = report
    setNotice(action === 'apply' ? t('Recommended settings applied.') : t('Kept your settings.'))
  } catch (error) {
    // leonida.exe refused the answer (its last stderr line) or was stopped at the limit, perhaps mid-write: the
    // launcher options stay as they are and the card is read again from the settings file, so it shows what was
    // actually written (still up for another try when nothing was).
    setNotice(error, true)
    await refreshRecommend()
  } finally {
    recommendBusy = false
    if (tab === 'Play') updateQuickGraphics()
    else updateChrome()
    if (tab === 'Setup') renderPane()
  }
}

/** A proposed line's name as the settings pages show it: the launcher option's label (console, budgets), else the
 * game setting's translated label, else its raw key. */
function recommendLabel(line: RecommendLine): string {
  const option =
    line.launcher_option === 'console' ? 'console'
    : line.launcher_option === 'stream_budget' ? 'streamBudget'
    : line.launcher_option === 'card_budget' ? 'cardBudget'
    : null
  const field = option ? launchFields.find(f => f.key === option) : undefined
  if (field) return field.label
  const label = definitions.get(line.key)?.label
  return label ? t(label) : line.key
}

/** Offered once, on a new install the player has not answered yet, when something would change. */
function renderRecommendOnPlay(): string {
  const r = recommendReport
  if (!r || !r.new_install || r.answer !== null || r.changes === 0) return ''
  const changed = r.settings.filter(line => line.change)
  const items = changed
    .slice(0, 6)
    .map(line => `<li><span title="${esc(line.key)}">${esc(recommendLabel(line))}</span> → <strong>${esc(line.proposed)}</strong> <span class="mfg-inline-sub">${esc(line.reason)}</span></li>`)
    .join('')
  return `
    <div class="mfg-inline-bar">
      <div class="mfg-inline-info">
        <span class="dot ok"></span>
        <span>
          <strong>${esc(t('Recommended settings for this PC'))}</strong>
          <span class="mfg-inline-sub">${esc(r.hardware.summary)}</span>
          <ul class="recommend-list">${items}</ul>
        </span>
      </div>
      <div class="mfg-inline-actions">
        <button type="button" class="btn sm" data-action="recommend-decline"${recommendBusy || process?.active ? ' disabled' : ''}>${esc(t('No thanks'))}</button>
        <button type="button" class="btn sm primary" data-action="recommend-apply"${recommendBusy || process?.active ? ' disabled' : ''}>${esc(t('Apply'))}</button>
      </div>
    </div>`
}

/** `leonida fg-tools --json`: what the game would find for frame generation (an MFG Unlocker or OptiScaler beside
 * it) and what it would do with them. Null when this leonida.exe cannot say. */
interface FgTools {
  card: string
  mfg_unlocker: { path: string; version: string | null } | null
  optiscaler: { path: string; version: string | null } | null
  lines: { level: 'info' | 'warn'; text: string }[]
  summary: string
}
let fgTools: FgTools | null = null

async function refreshFgTools(): Promise<void> {
  if (!config.paths.leonidaExe) return
  try {
    fgTools = await invoke<FgTools | null>('fg_tools', { config })
  } catch {
    fgTools = null
  }
  if (tab === 'Play') updateQuickGraphics()
}

/** A line under the frame generation settings when a tool of the player's own (an MFG Unlocker or OptiScaler) sits
 * beside the game: what was found and what the game will do with it, in the game's words, its warnings first. */
function renderFgToolsOnPlay(): string {
  const found = fgTools
  if (!found || (!found.mfg_unlocker && !found.optiscaler)) return ''
  const warns = found.lines.filter(line => line.level === 'warn')
  const names = [
    found.optiscaler ? `OptiScaler${found.optiscaler.version ? ` ${found.optiscaler.version}` : ''}` : '',
    found.mfg_unlocker ? `MFG Unlocker${found.mfg_unlocker.version ? ` ${found.mfg_unlocker.version}` : ''}` : '',
  ].filter(Boolean)
  return `
    <div class="mfg-inline-bar${warns.length ? ' is-missing' : ''}">
      <div class="mfg-inline-info">
        <span class="dot ${warns.length ? 'warn' : 'ok'}"></span>
        <span>
          <strong>${esc(t('Found beside the game'))}: ${esc(names.join(', '))}</strong>
          <span class="mfg-inline-sub">${esc(warns.length ? warns[0].text : found.summary)}</span>
        </span>
      </div>
    </div>`
}

function updateQuickGraphics(): void {
  const host = el('quick-graphics-body')
  if (host) host.innerHTML = renderQuickGraphicsInner()
  updateChrome()
}

/** "36 s", "6 min 12 s", "1 h 4 min" for a duration in seconds. */
function formatSecs(seconds: number): string {
  const s = Math.max(0, Math.round(seconds))
  if (s >= 3600) return t('{h} h {m} min', { h: Math.floor(s / 3600), m: Math.floor((s % 3600) / 60) })
  if (s >= 60) return s % 60 ? t('{m} min {s} s', { m: Math.floor(s / 60), s: s % 60 }) : t('{m} min', { m: s / 60 })
  return t('{s} s', { s })
}

/** "2 h ago", "3 days ago" for a Unix time in seconds. */
function formatAgo(unix: number): string {
  const s = Math.max(0, Math.floor(Date.now() / 1000 - unix))
  if (s < 60) return t('just now')
  if (s < 3600) return t('{n} min ago', { n: Math.floor(s / 60) })
  if (s < 86400) return t('{n} h ago', { n: Math.floor(s / 3600) })
  const days = Math.floor(s / 86400)
  return days === 1 ? t('yesterday') : t('{n} days ago', { n: days })
}

function formatCount(n: number): string {
  return n.toLocaleString(LOCALES[lang])
}

/** The last three parts of a path (Documents\GTA\GTA6), the whole path in the tooltip. */
function shortPath(path: string): string {
  const parts = path.replace(/[\\/]+$/, '').split(/[\\/]/).filter(Boolean)
  return parts.length > 3 ? parts.slice(-3).join('\\') : path
}

/** The checks of Prepare the PC that want something (bad or warn). */
function setupProblems(): SetupCheck[] {
  return setupChecks.filter(c => c.status === 'bad' || c.status === 'warn')
}

/** A check's title inside a sentence: lower-case first letter unless it starts an acronym (NVIDIA, GPU). */
function inSentence(text: string): string {
  return text.length > 1 && text[1] === text[1].toLowerCase() ? text[0].toLowerCase() + text.slice(1) : text
}

/** The Play page's status line: state · console · upscaler · frame generation, from the config and settings.ini. */
function playStatusParts(): string[] {
  const parts: string[] = []
  const consoleLabel = config.launch.console === 'series-x' ? 'Series X' : config.launch.console === 'series-s' ? 'Series S' : ''
  if (consoleLabel) parts.push(consoleLabel)
  const up = settingValue('upscaler')
  if (up === 'dlss' || up === 'fsr') {
    const mode = settingValue('upscaler_mode')
    parts.push(mode !== 'default' ? `${displayToken(up)} ${formatChoiceLabel(mode)}` : displayToken(up))
  } else if (up === 'off') {
    parts.push(t('No upscaler'))
  }
  const fg = settingValue('frame_generation')
  if (fg !== 'default' && fg !== 'off') parts.push(t('generation {n}', { n: displayToken(fg) }))
  return parts
}

/** The status word and its dot: green only for ready and running. */
function playState(): { text: string; dot: string } {
  if (stopping) return { text: t('Stopping…'), dot: 'warn' }
  if (process?.active) {
    if (precompilePhase()) return { text: t('Preparing the game'), dot: 'live' }
    if (process.kind === 'play') return { text: t('Running'), dot: 'live' }
    if (process.kind === 'shaders') return { text: t('Preparing Shaders'), dot: 'live' }
    return { text: t('NV Profile…'), dot: 'live' }
  }
  if (starting) return { text: t('Starting…'), dot: 'live' }
  if (process?.failed) return { text: t('Last run failed'), dot: 'danger' }
  if (ready) return { text: t('Ready'), dot: 'ok' }
  return { text: t('Setup required'), dot: 'warn' }
}

function updatePlayHero(): void {
  const kicker = el('hero-status')
  if (kicker) {
    const state = playState()
    const parts = [state.text, ...(ready ? playStatusParts() : [])]
    kicker.innerHTML = `<span class="dot ${state.dot}"></span><span>${esc(parts.join(' · '))}</span>`
  }
  const lede = el('hero-lede')
  if (lede) lede.textContent = heroLede()
  const prep = el<HTMLButtonElement>('hero-setup-btn')
  if (prep) {
    const n = setupProblems().length
    prep.textContent = n === 1 ? t('Prepare the PC · 1 point') : n ? t('Prepare the PC · {n} points', { n }) : t('PC Setup')
  }
}

function heroLede(): string {
  if (!ready) return t('One step: show Mandy where the game is. Everything else is set up for you.')
  const precompile = precompilePhase()
  if (precompile && process) {
    const count =
      precompile.phase === 'pipelines'
        ? t('Pipelines · {done} / {total}', { done: formatCount(process.done ?? 0), total: formatCount(process.total ?? 0) })
        : t('Translating the shaders')
    return precompile.left > 0 ? `${count} · ${t('{left} left', { left: leftText(precompile.left) })}` : count
  }
  if (process?.active && process.kind === 'play' && !precompilePhase()) {
    return t('The game is running. Quick settings apply at the next start.')
  }
  const known = stats.known ?? 0
  const readyCount = stats.ready
  if (readyCount == null) return t('Quick settings save automatically and apply when the game starts.')
  if (known > 0 && readyCount >= known) {
    return t('The {n} pipelines are precompiled: the game starts without compiling shaders on the way.', { n: formatCount(known) })
  }
  if (known > 0) {
    return t('{ready} of {known} pipelines precompiled: the rest are made before the game, at the next start.', {
      ready: formatCount(readyCount),
      known: formatCount(known),
    })
  }
  return t('Quick settings save automatically and apply when the game starts.')
}

function renderIssueInner(): string {
  const problems = setupProblems()
  if (!problems.length) return ''
  const names = problems.map(c => inSentence(t(c.title))).join(', ')
  return `${icons.alert}<span><b>${esc(problems.length === 1 ? t('1 point to fix') : t('{n} points to fix', { n: problems.length }))}</b>${esc(t(': {names}', { names }))}</span>
    <button type="button" class="link-btn issue-open" data-tab="Setup">${esc(t('Open'))}</button>`
}

function updateIssueLine(): void {
  const line = el('play-issue')
  if (!line) return
  const html = renderIssueInner()
  line.hidden = !html
  line.innerHTML = html
}

function statRow(label: string, value: string | null, hint = ''): string {
  return `<div class="kv"><span>${esc(label)}</span><span class="mono${value ? '' : ' unknown'}"${hint && !value ? ` title="${esc(hint)}"` : ''}>${esc(value ?? '—')}${!value && hint ? `<small>${esc(hint)}</small>` : ''}</span></div>`
}

function renderPipelinesInner(): string {
  const known = stats.known ?? null
  const readyCount = stats.ready ?? null
  const upToDate = known != null && known > 0 && readyCount != null && readyCount >= known && !precompilePhase()
  const afterFirst = t('after the first start')
  const played = stats.lastStopAt ?? stats.lastStartAt ?? null
  const game = config.paths.gameDir
  return `
    <h2 class="card-h">${esc(t('Pipelines'))}${
      upToDate ? `<span class="card-state"><span class="dot ok"></span>${esc(t('up to date'))}</span>` : ''
    }</h2>
    <div class="fig">${
      readyCount != null
        ? `<b>${esc(formatCount(readyCount))}</b><span>${esc(t('precompiled'))}</span>`
        : `<b class="unknown">—</b><span>${esc(t('counted at the first start'))}</span>`
    }</div>
    ${statRow(t('Checked at the last start'), stats.lastCheckSecs != null ? formatSecs(stats.lastCheckSecs) : null, afterFirst)}
    ${statRow(t('First preparation'), stats.lastFullPrecompileSecs != null ? formatSecs(stats.lastFullPrecompileSecs) : null, afterFirst)}
    ${statRow(t('Last played'), played != null ? formatAgo(played) : null)}
    <div class="kv"><span>${esc(t('Game'))}</span><button type="button" class="mono kv-link" data-jump-settings="game" title="${esc(game)}">${esc(game ? shortPath(game) : t('Not set'))}</button></div>`
}

function updatePipelinesCard(): void {
  const host = el('pipelines-body')
  if (host) host.innerHTML = renderPipelinesInner()
}

/** The rail's "This PC" block: card, video memory, driver, console profile. */
function renderRailPcInner(): string {
  const vram = hardware?.vramBytes != null ? `${Math.round(hardware.vramBytes / 2 ** 30)} ${t('GB')}` : '—'
  const consoleLabel = config.launch.console === 'series-x' ? 'Series X' : 'Series S'
  return `
    <h3>${esc(t('This PC'))}</h3>
    <div title="${esc(hardware?.gpu ?? '')}"><span>${esc(t('Card'))}</span><span>${esc(hardware ? compactGpuName(hardware.gpu).replace(/\s+GPU$/i, '') : '—')}</span></div>
    <div><span>${esc(t('Video memory'))}</span><span>${esc(vram)}</span></div>
    <div><span>${esc(t('Driver'))}</span><span>${esc(hardware?.driver ?? '—')}</span></div>
    <div><span>${esc(t('Profile'))}</span><span>${esc(consoleLabel)}</span></div>`
}

function updateFactsBar(): void {
  const rail = el('rail-pc')
  if (rail) rail.innerHTML = renderRailPcInner()
  updatePipelinesCard()
  updatePlayHero()
}

function renderPlay(): string {
  const scene = `<div class="hero-scene" aria-hidden="true">${heroScene}</div>`
  const hero = `
    <section class="hero" aria-label="${esc(t('Play'))}">
      ${scene}
      <div class="hero-copy">
        <p class="hero-status" id="hero-status"></p>
        <h1 class="hero-title" id="hero-title">${getPageTitleHtml()}</h1>
        <p class="hero-lede" id="hero-lede"></p>
        <div class="hero-actions">
          <button type="button" class="btn primary big btn-launch" id="topbar-launch" data-action="topbar-launch">${icons.play}<span>${esc(t('Play'))}</span></button>
          <button type="button" class="btn big ghost" id="hero-setup-btn" data-tab="Setup">${esc(t('PC Setup'))}</button>
        </div>
      </div>
    </section>
    <div class="issue" id="play-issue" role="status"${setupProblems().length ? '' : ' hidden'}>${renderIssueInner()}</div>`

  if (!ready) {
    return `
      <div class="play-stack">
        ${hero}
        <div class="play-body">${renderFirstRunSetup()}</div>
      </div>`
  }

  return `
    <div class="play-stack">
      ${hero}
      <div class="play-body">
        <section class="live-panel" id="hero-telemetry" aria-label="${esc(t('Live game stats'))}" hidden>
          <div class="live-stat">
            <span class="live-stat-label">${esc(t('Frame rate'))}</span>
            <span class="live-stat-val" id="telemetry-fps">—</span>
          </div>
          <div class="live-stat">
            <span class="live-stat-label">${esc(t('Frame time'))}</span>
            <span class="live-stat-val" id="telemetry-ms">—</span>
          </div>
          <div class="live-stat">
            <span class="live-stat-label">${esc(t('Session'))}</span>
            <span class="live-stat-val" id="telemetry-elapsed">00:00</span>
          </div>
        </section>
        <div class="play-grid">
          <section class="card pipelines-card" aria-label="${esc(t('Pipelines'))}">
            <div id="pipelines-body">${renderPipelinesInner()}</div>
            <div class="prep" id="shader-drawer" aria-label="${esc(t('Shader preparation'))}" hidden>
              <div class="prep-head">
                <span class="dot live"></span>
                <span class="prep-title" id="shader-title">${esc(t('Preparing Shaders'))}</span>
                <span class="prep-pct mono" id="shader-pct">…</span>
                <button type="button" class="btn sm ghost" id="shader-cancel" data-action="stop-process">${esc(t('Cancel'))}</button>
              </div>
              <div class="progress-track indeterminate" id="shader-track" role="progressbar" aria-label="${esc(t('Shader preparation progress'))}">
                <div class="progress-fill" id="shader-fill"></div>
              </div>
              <div class="prep-meta"><span id="shader-msg">${esc(t('Starting…'))}</span><span id="shader-left"></span></div>
              <dl class="shader-counters" id="shader-counters">
                <div class="shader-counter"><dt>${esc(t('Translated'))}</dt><dd id="shader-c-translated">—</dd></div>
                <div class="shader-counter"><dt>${esc(t('Cached'))}</dt><dd id="shader-c-cached">—</dd></div>
                <div class="shader-counter"><dt>${esc(t('Pipelines'))}</dt><dd id="shader-c-pipelines">—</dd></div>
                <div class="shader-counter"><dt>${esc(t('Elapsed'))}</dt><dd id="shader-c-elapsed">00:00</dd></div>
              </dl>
            </div>
          </section>

          <section class="card quick-card" aria-label="${esc(t('Quick graphics settings'))}">
            <h2 class="card-h">${esc(t('Quick settings'))}
              <button type="button" class="link-btn" data-jump-settings="graphics">${esc(t('All settings'))}</button>
            </h2>
            <div id="quick-graphics-body">${renderQuickGraphicsInner()}</div>
          </section>
        </div>
      </div>
    </div>`
}

/* ============================================================================
 * SETTINGS VIEW (Downhill Revived Style: Clean Tabs, Flat Rows, Auto-Save)
 * ============================================================================ */

function renderTitleSettingRow(def: Definition): string {
  const isRes = def.launchOnly && def.key === 'resolution'
  const current = isRes ? config.launch.resolution : settingValue(def.key)
  const modified = isRes ? isLaunchModified('resolution') : isTitleModified(def.key)
  const dim = getFieldDimState(def.key)
  const id = 'setting-' + def.key
  const desc = dim.disabled && dim.offHint ? dim.offHint : friendlyDescriptions[def.key] ?? t(def.description)
  const label = t(def.label)

  let controlHtml = ''
  let cellClass = 'setting-control-cell'

  if (!isRes && (def.key === 'upscaler_sharpening' || def.key === 'gamma')) {
    const sl = formatSliderReadout(def.key, current)
    controlHtml = `
      <div class="slider-control">
        <input type="range" id="${id}" class="slider-input ${sl.isDefault ? 'is-default' : ''}"
          data-slider="${esc(def.key)}" min="${sl.min}" max="${sl.max}" step="1" value="${sl.index}"
          style="--fill:${sl.pct}%" aria-label="${esc(label)}"${dim.disabled ? ' disabled' : ''}>
        <span class="slider-readout ${sl.isDefault ? 'is-default' : ''}" id="slider-readout-${esc(def.key)}">${esc(sl.text)}</span>
      </div>`
  } else if (!isRes && segmentedTitleControls[def.key]) {
    controlHtml = renderSegmentedHtml('setting', def.key, current, segmentedTitleControls[def.key], dim.disabled)
  } else if (!isRes && isBinarySwitchDef(def)) {
    controlHtml = renderSegmentedHtml(
      'setting',
      def.key,
      current,
      [
        { value: 'default', label: t('Auto') },
        { value: 'off', label: t('Off') },
        { value: 'on', label: t('On') },
      ],
      dim.disabled,
    )
  } else {
    cellClass += ' wide'
    const defaultLabel = isRes
      ? t('Auto (Desktop)')
      : def.defaultDetail
        ? t('Auto ({value})', { value: formatChoiceLabel(def.defaultDetail) })
        : t('Auto')
    const opts: [string, string][] = [
      ['default', defaultLabel],
      ...def.choices.map(choice => [choice, formatChoiceLabel(choice)] as [string, string]),
    ]
    const attr = isRes ? 'data-option="resolution"' : `data-setting="${esc(def.key)}"`
    controlHtml = `
      <div class="select-wrap">
        <select id="${id}" class="select-native" ${attr}${dim.disabled ? ' disabled' : ''}>
          ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
        </select>
        <span class="select-chevron">${icons.chevron}</span>
      </div>`
  }

  return `
    <div class="setting-row ${modified ? 'is-modified' : ''} ${dim.disabled ? 'is-dimmed' : ''}" data-row-key="${esc(def.key)}">
      <div class="setting-info">
        <div class="setting-label-row">
          <label class="setting-label" for="${id}">${esc(label)}</label>
          <span class="mod-dot" title="${esc(t('Modified from default'))}"></span>
        </div>
        <p class="setting-desc">${esc(desc)}</p>
      </div>
      <div class="${cellClass}">
        <button type="button" class="btn sm icon-only ghost revert-btn"
          data-revert-kind="${isRes ? 'option' : 'setting'}" data-revert-key="${esc(def.key)}"
          title="${esc(t('Reset {what}', { what: label }))}" aria-label="${esc(t('Reset {what}', { what: label }))}"${dim.disabled ? ' disabled' : ''}>${icons.revert}</button>
        ${controlHtml}
      </div>
    </div>`
}

function renderLaunchFieldRow(field: LaunchFieldMeta): string {
  const id = field.control === 'dll' ? 'path-mfgUnlocker' : 'option-' + field.key
  const val = config.launch[field.key]
  const modified = isLaunchModified(field.key)
  const dim = getFieldDimState(field.key)

  let desc = dim.disabled && dim.offHint ? dim.offHint : field.description
  let extraAction = ''

  if (field.key === 'useMfgUnlocker' && !dim.disabled) {
    const stack = dlssFgStackState()
    if (stack.checked) {
      if (stack.streamlineReady && stack.mfgReady) {
        desc = t('MFG-Unlocker v1.7.3 verified — unlocks native DLSS Frame Gen (2×–4×) on RTX 20/30.')
      } else {
        desc = t('Requires NVIDIA Streamline + MFG-Unlocker runtimes to unlock DLSS Frame Gen on RTX 20/30.')
        extraAction = `<button type="button" class="btn sm primary" data-action="install-dlss-fg">${icons.download}<span>${esc(t('Install'))}</span></button>`
      }
    }
  }

  if (field.control === 'dll') {
    const strVal = String(val ?? '')
    return `
      <div class="setting-row is-path-row ${modified ? 'is-modified' : ''}" data-row-key="${esc(field.key)}">
        <div class="setting-path-head">
          <div class="setting-info">
            <div class="setting-label-row">
              <label class="setting-label" for="${id}">${esc(field.label)}</label>
              <span class="mod-dot" title="${esc(t('Modified from default'))}"></span>
            </div>
            <p class="setting-desc">${esc(desc)}</p>
          </div>
          <button type="button" class="btn sm icon-only ghost revert-btn"
            data-revert-kind="option" data-revert-key="${esc(field.key)}"
            title="${esc(t('Clear {what}', { what: field.label }))}" aria-label="${esc(t('Clear {what}', { what: field.label }))}">${icons.revert}</button>
        </div>
        <div class="path-input-group">
          <input class="input" id="${id}" data-path="mfgUnlocker" spellcheck="false"
            value="${esc(strVal)}" placeholder="${esc(t('Auto · uses built-in mfg/MFGUnlocker.dll'))}" title="${esc(strVal)}">
          ${strVal ? `<button type="button" class="btn sm icon-only ghost" data-clear-path="mfgUnlocker" title="${esc(t('Clear override'))}" aria-label="${esc(t('Clear override'))}">${icons.close}</button>` : ''}
          <button type="button" class="btn sm" data-pick="mfgUnlocker">${icons.folder}<span>${esc(t('Browse'))}</span></button>
        </div>
      </div>`
  }

  let controlHtml = ''
  let cellClass = 'setting-control-cell'

  if (field.control === 'segmented' && field.choices) {
    controlHtml = renderSegmentedHtml(
      'option',
      field.key,
      String(val),
      field.choices.map(([v, l]) => ({ value: v, label: l })),
      dim.disabled,
    )
  } else if (field.control === 'select' && field.choices) {
    cellClass += ' wide'
    controlHtml = `
      <div class="select-wrap">
        <select id="${id}" class="select-native" data-option="${esc(field.key)}"${dim.disabled ? ' disabled' : ''}>
          ${field.choices.map(([v, l]) => `<option value="${esc(v)}"${String(val) === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
        </select>
        <span class="select-chevron">${icons.chevron}</span>
      </div>`
  } else if (field.control === 'toggle') {
    controlHtml = `
      ${extraAction}
      <label class="switch">
        <input id="${id}" type="checkbox" data-option="${esc(field.key)}"${val ? ' checked' : ''}${dim.disabled ? ' disabled' : ''}>
        <span class="switch-track"></span>
      </label>`
  } else {
    cellClass += ' num-cell'
    controlHtml = `
      <div class="num-wrap ${field.unit ? 'has-unit' : ''}">
        <input id="${id}" class="input" type="number" data-option="${esc(field.key)}"
          value="${val == null ? '' : esc(val)}"
          ${field.min != null ? `min="${field.min}"` : ''}
          ${field.max != null ? `max="${field.max}"` : ''}
          step="${field.control === 'integer' ? '1' : 'any'}"
          placeholder="${esc(field.placeholder ?? '')}"${dim.disabled ? ' disabled' : ''}>
        ${field.unit ? `<span class="num-unit">${esc(field.unit)}</span>` : ''}
      </div>`
  }

  return `
    <div class="setting-row ${modified ? 'is-modified' : ''} ${dim.disabled ? 'is-dimmed' : ''}" data-row-key="${esc(field.key)}">
      <div class="setting-info">
        <div class="setting-label-row">
          <label class="setting-label" for="${id}">${esc(field.label)}</label>
          <span class="mod-dot" title="${esc(t('Modified from default'))}"></span>
        </div>
        <p class="setting-desc">${esc(desc)}</p>
      </div>
      <div class="${cellClass}">
        <button type="button" class="btn sm icon-only ghost revert-btn"
          data-revert-kind="option" data-revert-key="${esc(field.key)}"
          title="${esc(t('Reset {what}', { what: field.label }))}" aria-label="${esc(t('Reset {what}', { what: field.label }))}"${dim.disabled ? ' disabled' : ''}>${icons.revert}</button>
        ${controlHtml}
      </div>
    </div>`
}

function renderPathSettingRow(key: keyof Paths): string {
  const field = pathFields.find(f => f.key === key)!
  const val = config.paths[key]
  const st = pathStates[key]
  const dotCls = st.state === 'ok' ? 'ok' : st.state === 'optional' ? 'hollow' : 'warn'
  const stateCls = st.state === 'ok' ? 'ok' : st.state === 'optional' ? '' : 'warn'
  const clearBtn =
    field.optional && val
      ? `<button type="button" class="btn sm icon-only ghost" data-clear-path="${field.key}" title="${esc(t('Clear {what}', { what: field.label }))}" aria-label="${esc(t('Clear {what}', { what: field.label }))}">${icons.close}</button>`
      : ''

  return `
    <div class="setting-row is-path-row" data-path-row="${field.key}">
      <div class="setting-path-head">
        <div class="setting-info">
          <div class="setting-label-row">
            <span class="dot ${dotCls}" id="path-dot-${field.key}"></span>
            <label class="setting-label" for="path-${field.key}">${esc(field.label)}</label>
            <span class="path-state-inline ${stateCls}" id="path-state-${field.key}">${esc(st.detail)}</span>
          </div>
          <p class="setting-desc">${esc(field.help)}</p>
        </div>
      </div>
      <div class="path-input-group">
        <input class="input" id="path-${field.key}" data-path="${field.key}" spellcheck="false"
          value="${esc(val)}" placeholder="${esc(field.help)}" title="${esc(val)}">
        ${clearBtn}
        <button type="button" class="btn sm" data-pick="${field.key}">${icons.folder}<span>${esc(t('Browse'))}</span></button>
      </div>
    </div>`
}

function renderFieldByKey(key: string): string {
  const def = definitions.get(key)
  if (def) return renderTitleSettingRow(def)
  const lf = launchFields.find(f => f.key === key)
  if (lf) return renderLaunchFieldRow(lf)
  return ''
}

function renderUpscalingCallout(): string {
  const nvidia = isNvidiaGpu()
  const stack = dlssFgStackState()

  if (!nvidia) {
    return `
      <div class="callout" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <p class="callout-text">
            ${t('<strong>Recommended Setup:</strong> Enable <strong>FSR Quality</strong> and <strong>FSR 2× Frame Generation</strong> for smooth 60+ FPS on AMD and Intel GPUs.')}
          </p>
        </div>
        <div class="callout-actions">
          <button type="button" class="btn sm primary" data-action="apply-best-preset">${esc(t('Apply FSR 2× Setup'))}</button>
        </div>
      </div>`
  }

  const needsInstall = stack.checked && (!stack.streamlineReady || !stack.mfgReady)
  return `
    <div class="callout" role="note">
      <div class="callout-body">
        <span class="callout-icon">${icons.spark}</span>
        <p class="callout-text">
          ${t('<strong>Native DLSS Frame Gen (RTX 20/30):</strong> Built-in <strong>MFG-Unlocker v1.7.3</strong> unlocks NVIDIA Streamline DLSS Frame Generation (2×–4×) + Reflex with far cleaner image quality than FSR Frame Gen.')}
        </p>
      </div>
      <div class="callout-actions">
        ${
          needsInstall
            ? `<button type="button" class="btn sm primary" data-action="install-dlss-fg">${icons.download}<span>${esc(t('Install DLSS FG + MFG'))}</span></button>`
            : ''
        }
        <button type="button" class="btn sm ${needsInstall ? '' : 'primary'}" data-action="apply-best-preset">${esc(t('Apply Best RTX Setup'))}</button>
      </div>
    </div>`
}

function renderDlssRuntimeCallouts(): string {
  if (!runtimesChecked || getFieldDimState('dlssInt8').disabled) return ''
  const features = [
    { enabled: settingValue('ray_reconstruction') === 'on', id: 'dlss-rr', label: 'DLSS Ray Reconstruction' },
    { enabled: config.launch.dlssInt8 !== 'off', id: 'dlss-int8', label: 'DLSS INT8 Accelerator' },
  ]
  const unavailable = !config.paths.leonidaExe
  const disabled = unavailable || runtimeBusy || isBusyProcess() || updateInstalling
  return features
    .filter(({ enabled, id }) => enabled && packages.some(pkg => pkg.id === id && pkg.status === 'Missing'))
    .map(({ id, label }) => `
      <div class="callout" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <p class="callout-text">${t('Install the <strong>{name}</strong> runtime to use this setting.', { name: esc(label) })}</p>
        </div>
        <div class="callout-actions">
          <button type="button" class="btn sm primary" data-runtime="${esc(id)}" data-unavailable="${unavailable}"${disabled ? ' disabled' : ''}>
            ${icons.download}<span>${esc(t('Install {name}', { name: label }))}</span>
          </button>
        </div>
      </div>`)
    .join('')
}

function formatKeyLabel(token: string): string {
  const map: Record<string, string> = {
    Mouse1: 'LMB',
    Mouse2: 'RMB',
    Mouse3: 'MMB',
    Mouse4: 'MB4',
    Mouse5: 'MB5',
    WheelUp: t('Wheel ↑'),
    WheelDown: t('Wheel ↓'),
    CapsLock: 'Caps',
    Backspace: 'Bksp',
    Left: '←',
    Up: '↑',
    Right: '→',
    Down: '↓',
  }
  if (map[token]) return map[token]
  if (/^0x[0-9a-f]{2}$/i.test(token)) {
    const code = Number.parseInt(token.slice(2), 16)
    if (code >= 0x70 && code <= 0x7b) return `F${code - 0x6f}`
    if (code >= 0x60 && code <= 0x69) return `Num${code - 0x60}`
    const vkNames: Record<number, string> = {
      0x14: 'Caps',
      0x21: 'PgUp',
      0x22: 'PgDn',
      0x23: 'End',
      0x24: 'Home',
      0x2d: 'Ins',
      0x2e: 'Del',
      0xa0: 'LShift',
      0xa1: 'RShift',
      0xa2: 'LCtrl',
      0xa3: 'RCtrl',
      0xa4: 'LAlt',
      0xa5: 'RAlt',
      0xba: ';',
      0xbb: '=',
      0xbc: ',',
      0xbd: '-',
      0xbe: '.',
      0xbf: '/',
      0xc0: '`',
      0xdb: '[',
      0xdc: '\\',
      0xdd: ']',
      0xde: "'",
    }
    if (vkNames[code]) return vkNames[code]
  }
  return token
}

function domKeyToToken(event: KeyboardEvent): string | null {
  const { code, key } = event
  if (/^Key([A-Z])$/.test(code)) return code.slice(3)
  if (/^Digit([0-9])$/.test(code)) return code.slice(5)
  if (key.length === 1 && /^[a-z0-9]$/i.test(key)) return key.toUpperCase()
  const named: Record<string, string> = {
    Backspace: 'Backspace',
    Tab: 'Tab',
    Enter: 'Enter',
    NumpadEnter: 'Enter',
    ShiftLeft: 'Shift',
    ShiftRight: 'Shift',
    ControlLeft: 'Ctrl',
    ControlRight: 'Ctrl',
    AltLeft: 'Alt',
    AltRight: 'Alt',
    CapsLock: 'CapsLock',
    Space: 'Space',
    ArrowLeft: 'Left',
    ArrowUp: 'Up',
    ArrowRight: 'Right',
    ArrowDown: 'Down',
  }
  if (named[code]) return named[code]
  if (/^F([1-9]|1[0-2])$/.test(code)) {
    return code
  }
  if (/^Numpad([0-9])$/.test(code)) {
    return 'Num' + code.slice(6)
  }
  const extraVk: Record<string, number> = {
    CapsLock: 0x14,
    PageUp: 0x21,
    PageDown: 0x22,
    End: 0x23,
    Home: 0x24,
    Insert: 0x2d,
    Delete: 0x2e,
    Semicolon: 0xba,
    Equal: 0xbb,
    Comma: 0xbc,
    Minus: 0xbd,
    Period: 0xbe,
    Slash: 0xbf,
    Backquote: 0xc0,
    BracketLeft: 0xdb,
    Backslash: 0xdc,
    BracketRight: 0xdd,
    Quote: 0xde,
  }
  if (extraVk[code] != null) {
    return '0x' + extraVk[code].toString(16).toUpperCase().padStart(2, '0')
  }
  return null
}

function mouseButtonToToken(button: number): string | null {
  switch (button) {
    case 0:
      return 'Mouse1'
    case 2:
      return 'Mouse2'
    case 1:
      return 'Mouse3'
    case 3:
      return 'Mouse4'
    case 4:
      return 'Mouse5'
    default:
      return null
  }
}

async function refreshBindings(notify = false): Promise<void> {
  bindingsLoading = true
  bindingsError = undefined
  try {
    const payload = await invoke<BindingsPayload>('load_bindings', {
      bindingsPath: config.paths.bindings,
      gameDir: config.paths.gameDir,
    })
    bindingsState = payload.bindings
    bindingsPath = payload.path
    bindingsExists = payload.exists
    if (notify) setNotice(t('Reloaded bindings.ini from disk.'))
  } catch (error) {
    bindingsError = error instanceof Error ? error.message : String(error)
    if (notify) setNotice(error, true)
  } finally {
    bindingsLoading = false
    if (tab === 'Settings' && settingsTab === 'keybinds') drawSettingsTabContent()
  }
}

async function persistBindings(label = t('Saved')): Promise<void> {
  if (!bindingsState) return
  savingCount++
  updateSyncPill()
  try {
    const payload = await invoke<BindingsPayload>('save_bindings', {
      bindingsPath: config.paths.bindings,
      gameDir: config.paths.gameDir,
      bindings: bindingsState,
    })
    bindingsState = payload.bindings
    bindingsPath = payload.path
    bindingsExists = payload.exists
    bindingsError = undefined
    if (!config.paths.bindings && payload.path) {
      config.paths.bindings = payload.path
      await invoke<void>('save_config', { config })
    }
    flashSaved(label)
  } catch (error) {
    setNotice(error, true)
  } finally {
    savingCount = Math.max(0, savingCount - 1)
    updateSyncPill()
  }
}

function scheduleBindingsSave(label = t('Saved'), delay = 180): void {
  window.clearTimeout(bindingsSaveTimer)
  bindingsSaveTimer = window.setTimeout(() => {
    void persistBindings(label)
  }, delay)
}

function commitCapturedKey(token: string): void {
  if (!capturingBind || !bindingsState) return
  const { action, index } = capturingBind
  capturingBind = null
  const current = [...(bindingsState.keys[action] ?? [])]
  const existingIdx = current.findIndex(k => k.toLowerCase() === token.toLowerCase())
  if (index === null) {
    if (existingIdx === -1) current.push(token)
  } else {
    if (existingIdx !== -1 && existingIdx !== index) {
      current.splice(existingIdx, 1)
    }
    const targetIdx = Math.min(index, current.length)
    if (targetIdx < current.length) current[targetIdx] = token
    else current.push(token)
  }
  bindingsState.keys[action] = current
  drawSettingsTabContent()
  void persistBindings(t('Keybind saved'))
}

/** The launcher's Language (config.language, "" = Auto: Windows'). The window shows a new one once it reloads. */
function renderLanguageRow(): string {
  const current = config.language ?? ''
  const auto = LANGUAGES.find(([code]) => code === systemLanguage())?.[1] ?? 'English'
  const choices: [string, string][] = [['', t('Auto ({language})', { language: auto })], ...LANGUAGES]
  const pending = pickLanguage(current) !== lang
  const busy = !!process?.active
  const reload = pending
    ? `<button type="button" class="btn sm primary" data-action="reload-language"${busy ? ` disabled title="${esc(t('Available once the game or the shader preparation has stopped.'))}"` : ''}>${esc(t('Reload now'))}</button>`
    : ''
  return `
    <div class="setting-row" data-row-key="language">
      <div class="setting-info">
        <div class="setting-label-row">
          <label class="setting-label" for="launcher-language">${esc(t('Language'))}</label>
        </div>
        <p class="setting-desc">${esc(pending ? t('Saved: the window shows the new language once it reloads (Reload now, or the next start of the launcher).') : t("The launcher's language. Auto follows Windows. The game's menu and overlay follow it too, unless a language is chosen in the game's own F1 menu."))}</p>
      </div>
      <div class="setting-control-cell wide">
        ${reload}
        <div class="select-wrap">
          <select id="launcher-language" class="select-native" data-language="1">
            ${choices.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
          </select>
          <span class="select-chevron">${icons.chevron}</span>
        </div>
      </div>
    </div>`
}

function renderAppearanceSection(): string {
  const active = detectActivePreset(config.theme)
  const custom = hasCustomTokenOverrides(config.theme)
  const preset = getPreset(active)
  const resolved = resolveEffectiveTokens(config.theme)
  const chips = PALETTE_PRESETS.map(p => {
    const pressed = p.id === active && !custom
    return `<button type="button" class="theme-chip" data-preset="${p.id}" aria-pressed="${pressed}" title="${esc(p.tagline)}">
      <span class="theme-chip-dots" aria-hidden="true">
        <span style="background:${p.tokens.bg}"></span>
        <span style="background:${p.tokens.surface}"></span>
        <span style="background:${p.tokens.accent}"></span>
      </span>
      <span>${esc(p.name)}</span>
    </button>`
  }).join('')

  return `
    <div class="adv-section">
      <h3 class="adv-section-title">${esc(t('Appearance & Theme'))}</h3>
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Interface size'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Auto grows the launcher with its window, so a maximized window on a big screen gets bigger text and controls.'))}</p>
          </div>
          <div class="setting-control-cell">${renderUiScaleControl()}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Color Theme'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Applies to the Mandy launcher and all in-game overlays (F3 performance panel, F1 menu, pipeline progress). Default: Mandy.'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="theme-presets-inline">${chips}</div>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Palette Studio'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Fine-tune individual background, surface, text, and accent colors for both launcher and overlays.'))}</p>
          </div>
          <div class="setting-control-cell">
            <button type="button" class="palette-trigger" id="palette-trigger"
              data-action="open-palette" aria-haspopup="dialog" aria-expanded="${paletteOpen}" aria-controls="palette-drawer">
              <span class="swatch-trio" id="palette-trigger-swatches" aria-hidden="true">
                ${[resolved.bg, resolved.surface, resolved.accent].map(c => `<span class="swatch-dot" style="background:${c}"></span>`).join('')}
              </span>
              <span id="palette-trigger-name">${esc(custom ? t('{name} (Custom)', { name: preset.name }) : preset.name)}</span>
            </button>
          </div>
        </div>
      </div>
    </div>`
}

function renderKeybindsTab(): string {
  if (bindingsLoading && !bindingsState) {
    return `<div class="empty-state">${esc(t('Loading bindings.ini…'))}</div>`
  }
  if (!bindingsState) {
    return `<div class="empty-state">${esc(bindingsError || t('Could not load bindings.ini.'))}
      <div style="margin-top:10px"><button type="button" class="btn sm" data-action="reload-bindings">${icons.refresh}<span>${esc(t('Retry'))}</span></button></div>
    </div>`
  }
  const b = bindingsState
  const aimSliderPct = Math.max(0, Math.min(100, ((b.aimSensitivity - 0.0001) / (0.01 - 0.0001)) * 100))
  const stickSliderPct = Math.max(0, Math.min(100, ((b.sensitivity - 0.01) / (0.5 - 0.01)) * 100))

  const groupsHtml = keybindGroups
    .map(group => {
      const rowsHtml = group.actions
        .map(action => {
          const bound = b.keys[action.key] ?? []
          const isCapturingHere = capturingBind?.action === action.key
          const pillsHtml = bound
            .map((token, idx) => {
              if (isCapturingHere && capturingBind?.index === idx) {
                return `<span class="kb-capture-box">
                  <span class="kb-capture-prompt">${esc(t('Press key / mouse…'))}</span>
                  <button type="button" class="btn sm ghost" data-kb-bind-esc="1" title="${esc(t('Bind Escape key'))}">${esc(t('Esc'))}</button>
                  <button type="button" class="btn sm ghost" data-kb-cancel="1">${esc(t('Cancel'))}</button>
                </span>`
              }
              return `<span class="kb-pill">
                <button type="button" class="kb-pill-key" data-kb-capture="${esc(action.key)}" data-kb-index="${idx}" title="${esc(t('Click to rebind ({key})', { key: token }))}">${esc(formatKeyLabel(token))}</button>
                <button type="button" class="kb-pill-remove" data-kb-remove="${esc(action.key)}" data-kb-index="${idx}" aria-label="${esc(t('Remove {key} from {action}', { key: token, action: action.label }))}">${icons.close}</button>
              </span>`
            })
            .join('')

          const addCaptureHtml =
            isCapturingHere && capturingBind?.index === null
              ? `<span class="kb-capture-box">
                  <span class="kb-capture-prompt">${esc(t('Press key / mouse…'))}</span>
                  <button type="button" class="btn sm ghost" data-kb-bind-esc="1" title="${esc(t('Bind Escape key'))}">${esc(t('Esc'))}</button>
                  <button type="button" class="btn sm ghost" data-kb-cancel="1">${esc(t('Cancel'))}</button>
                </span>`
              : `<button type="button" class="kb-add-btn" data-kb-capture="${esc(action.key)}">${esc(bound.length ? t('+ Add') : t('+ Bind'))}</button>`

          return `
            <div class="setting-row">
              <div class="setting-info">
                <div class="setting-label-row">
                  <span class="setting-label">${esc(action.label)}</span>
                  <span class="kb-pad-tag">${esc(action.pad)}</span>
                </div>
                <p class="setting-desc">${esc(action.description)}</p>
              </div>
              <div class="setting-control-cell">
                <div class="kb-pills">${pillsHtml}${addCaptureHtml}</div>
              </div>
            </div>`
        })
        .join('')

      if (group.collapsible) {
        return `
          <details class="card adv-disclosure" id="kb-look-disclosure"${lookKeysOpen ? ' open' : ''}>
            <summary>
              <span class="card-head-left">
                <span class="card-title">${esc(group.title)}</span>
                <span class="card-subtitle">${esc(t('Hold Alt + mouse or use I/J/K/L for 360° minigames (hotwiring, lockpicking, fishing)'))}</span>
              </span>
              <span class="chevron">${icons.chevron}</span>
            </summary>
            <div class="flat-rows inset">${rowsHtml}</div>
          </details>`
      }

      return `
        <div class="adv-section">
          <h3 class="adv-section-title">${esc(group.title)}</h3>
          <div class="flat-rows">${rowsHtml}</div>
        </div>`
    })
    .join('')

  return `
    <div class="kb-toolbar">
      <div class="kb-toolbar-meta">
        <span class="kb-toolbar-path" title="${esc(bindingsPath)}">${esc(bindingsPath || 'bindings.ini')}${bindingsExists ? '' : esc(t(' (will be created on edit)'))}</span>
        <span class="kb-toolbar-hint">${esc(t('Click any binding to rebind with keyboard, mouse buttons (LMB–MB5), or scroll wheel. Esc cancels capture.'))}</span>
      </div>
      <button type="button" class="btn sm ghost" data-action="reload-bindings" title="${esc(t('Reload bindings.ini from disk'))}">
        ${icons.refresh}<span>${esc(t('Reload'))}</span>
      </button>
    </div>

    <div class="callout">
      <div class="callout-body">
        <span class="callout-icon">${icons.info}</span>
        <span class="callout-text">${t("<strong>In-game preset: Classic.</strong> Make sure GTA VI's in-game controller scheme (<strong>Pause → Settings → Controls</strong>) is set to <strong>Classic</strong> so <strong>Shift</strong> sprints, <strong>Ctrl</strong> crouches, <strong>Space</strong> jumps, and PC key prompts match your bindings.")}</span>
      </div>
    </div>

    <div class="adv-section">
      <h3 class="adv-section-title">${esc(t('Mouse, Aim & Sprint'))}</h3>
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Native 1:1 Mouse Aim'))}</span></div>
            <p class="setting-desc">${esc(t('Hooks the game camera for raw 1:1 mouse input without stick acceleration.'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="nativeAim"${b.nativeAim ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('1:1 Aim Sensitivity'))}</span></div>
            <p class="setting-desc">${esc(t('Radians per mouse count when Native 1:1 Aim is enabled (default 0.0015).'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="kb-sens-control">
              <input type="range" class="range" data-kb-range="aimSensitivity" min="0.0001" max="0.01" step="0.0001"
                value="${Math.min(0.01, Math.max(0.0001, b.aimSensitivity))}" style="--fill:${aimSliderPct}%">
              <input type="number" class="input num" data-kb-num="aimSensitivity" min="0.00005" max="0.05" step="0.0001"
                value="${b.aimSensitivity}">
            </div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Stick Look Sensitivity'))}</span></div>
            <p class="setting-desc">${esc(t('Fallback right-stick deflection per pixel when Native Aim is off or in weapon wheel (default 0.135).'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="kb-sens-control">
              <input type="range" class="range" data-kb-range="sensitivity" min="0.01" max="0.5" step="0.005"
                value="${Math.min(0.5, Math.max(0.01, b.sensitivity))}" style="--fill:${stickSliderPct}%">
              <input type="number" class="input num" data-kb-num="sensitivity" min="0.005" max="5" step="0.005"
                value="${b.sensitivity}">
            </div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Invert Y-Axis'))}</span></div>
            <p class="setting-desc">${esc(t('Swaps vertical up and down look direction for 1:1 mouse aim.'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="invertY"${b.invertY ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Menu & Map Mouse Cursor'))}</span></div>
            <p class="setting-desc">${esc(t('Enables hover selection, left/right click, wheel scroll, and map dragging with the mouse.'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="menuMouse"${b.menuMouse ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('On-Screen Button Prompts'))}</span></div>
            <p class="setting-desc">${esc(t('Shows PC keyboard key caps matching your bindings.ini, PlayStation symbols, or Xbox icons (applies on next launch).'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="radiogroup" aria-label="${esc(t('Button Prompts'))}">${promptStyleOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-prompts="${esc(opt.value)}" aria-pressed="${b.prompts === opt.value}">${esc(opt.label)}</button>`,
              )
              .join('')}</div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Native PC Actions'))}</span></div>
            <p class="setting-desc">${esc(t("Hooks GTA VI's native control system for H headlights, G quick-throw, X shoulder swap, Ctrl dive, RMB drive-by aim, and 0 ms minigame detection."))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="nativeActions"${b.nativeActions ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Scroll-Wheel Weapon Switch'))}</span></div>
            <p class="setting-desc">${esc(t('Scroll wheel cycles weapons on foot and items inside the Weapon Wheel (Map zoom and Menus unaffected).'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="wheelWeaponSwitch"${b.wheelWeaponSwitch ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Per-Seat Keyboard Driving & Aircraft'))}</span></div>
            <p class="setting-desc">${esc(t('W/S gas & brake, Space handbrake (cars) / boat jump (boats) / Auto Drive (Cinematic), Q/E aircraft yaw. F5 toggles off live.'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input type="checkbox" data-kb-bool="keyboardDriving"${b.keyboardDriving ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Vehicle Camera Auto-Center'))}</span></div>
            <p class="setting-desc">${esc(t('Auto holds the camera free for 1.5s after mouse motion (GTA V PC feel). F8 cycles live in-game.'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="radiogroup" aria-label="${esc(t('Vehicle Camera Auto-Center'))}">${autoCenterOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-autocenter="${esc(opt.value)}" aria-pressed="${b.vehicleAutoCenter === opt.value}">${esc(opt.label)}</button>`,
              )
              .join('')}</div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('Sprint Mode'))}</span></div>
            <p class="setting-desc">${esc(t('Only used if you bind an extra Auto-Sprint key (Shift already sprints on Classic via A).'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="radiogroup" aria-label="${esc(t('Sprint Mode'))}">${sprintModeOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-sprint="${esc(opt.value)}" aria-pressed="${b.sprintMode === opt.value}">${esc(opt.label)}</button>`,
              )
              .join('')}</div>
          </div>
        </div>
      </div>
    </div>

    ${groupsHtml}`
}

function drawSettingsTabContent(): void {
  const host = el('settings-content')
  if (!host) return

  // The sub-tab column: active tab and modified counts
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-settings-tab]')) {
    const active = btn.dataset.settingsTab === settingsTab
    btn.setAttribute('aria-selected', String(active))
  }
  updateSettingsTabCounts()

  // Update Reset Tab button label/visibility
  const resetBtn = el<HTMLButtonElement>('reset-tab-btn')
  if (resetBtn) {
    resetBtn.hidden = settingsTab === 'game'
  }

  if (settingsTab === 'graphics') {
    host.innerHTML = `
      <div class="flat-rows">${graphicsTabFields.map(renderFieldByKey).join('')}</div>
      <div class="adv-section">
        <h3 class="adv-section-title">${esc(t('Post-Processing & Screen Effects'))}</h3>
        <div class="flat-rows">${postfxFields.map(renderFieldByKey).join('')}</div>
      </div>`
    return
  }

  if (settingsTab === 'upscaling') {
    host.innerHTML = `
      ${renderUpscalingCallout()}
      ${renderDlssRuntimeCallouts()}
      <div class="flat-rows">${upscalingTabFields.map(renderFieldByKey).join('')}</div>`
    return
  }

  if (settingsTab === 'keybinds') {
    if (!bindingsState && !bindingsLoading && !bindingsError) {
      void refreshBindings()
    }
    host.innerHTML = renderKeybindsTab()
    return
  }

  if (settingsTab === 'game') {
    host.innerHTML = `
      <div class="flat-rows">
        ${renderLanguageRow()}
        ${gameTabLaunchFields.map(renderFieldByKey).join('')}
      </div>
      ${renderAppearanceSection()}
      <div class="adv-section">
        <h3 class="adv-section-title">${esc(t('Paths & Driver Profile'))}</h3>
        <div class="flat-rows">
          ${gameTabPathKeys.map(renderPathSettingRow).join('')}
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row">
                <span class="setting-label">${esc(t('NVIDIA Driver Shader Profile'))}</span>
              </div>
              <p class="setting-desc">${t('Applies NVIDIA driver profile tweaks via <code>mandy nvprofile</code> (may ask for admin rights).')}</p>
            </div>
            <div class="setting-control-cell">
              <button type="button" class="btn sm" data-process="profile">${icons.spark}<span>${esc(t('Apply NV Profile'))}</span></button>
            </div>
          </div>
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row">
                <span class="setting-label">${esc(t('Clear shader cache'))}</span>
              </div>
              <p class="setting-desc">${esc(t('Deletes the shaders and pipelines made so far; your saves stay. The next PLAY prepares them again.'))}</p>
            </div>
            <div class="setting-control-cell">
              <button type="button" class="btn sm" data-action="clear-cache">${esc(clearCacheArmed ? t('Click again to clear') : t('Clear'))}</button>
            </div>
          </div>
        </div>
      </div>`
    updateChrome()
    return
  }

  // Advanced tab: search bar + Engine Tuning + Overrides + Untested 65 engine fields
  const words = search.toLowerCase().trim().split(/\s+/).filter(Boolean)
  const matches = (...parts: string[]): boolean => {
    if (!words.length) return true
    const hay = parts.join(' ').toLowerCase()
    return words.every(w => hay.includes(w))
  }

  const filterKeys = (keys: string[], groupLabel: string): string =>
    keys
      .map(key => {
        const def = definitions.get(key)
        if (def && matches(groupLabel, key, def.label, def.description, t(def.label), t(def.description), ...def.choices)) {
          return renderTitleSettingRow(def)
        }
        const lf = launchFields.find(f => f.key === key)
        if (lf && matches(groupLabel, key, lf.label, lf.description, ...(lf.choices?.map(c => c[1]) ?? []))) {
          return renderLaunchFieldRow(lf)
        }
        return ''
      })
      .join('')

  const engineHtml = filterKeys(advancedEngineFields, 'engine performance tuning')
  const overridesHtml =
    filterKeys(advancedOverrideFields, 'overrides entitlements mfg unlocker') +
    (matches('shader replacements folder override', 'shaderReplace') ? renderPathSettingRow('shaderReplace') : '')

  const advancedDefs = [...definitions.values()].filter(def => def.advanced)
  let untestedCount = 0
  const untestedGroupsHtml = advancedGroups
    .map(group => {
      const defs = advancedDefs.filter(
        def =>
          advancedGroup(def) === group &&
          matches('untested engine graphics', group, def.key, def.label, def.description, t(def.label), t(def.description), ...def.choices),
      )
      if (!defs.length) return ''
      untestedCount += defs.length
      return `<div class="adv-group-title">${esc(group)} · ${defs.length}</div>
        <div class="flat-rows inset">${defs.map(renderTitleSettingRow).join('')}</div>`
    })
    .join('')

  let sections = ''
  if (matches('advanced options leonida variables more')) {
    const wrong = advancedWrongParts(config.launch.advanced ?? '')
    sections += `
      <div class="adv-section">
        <h3 class="adv-section-title">${esc(t('Advanced options'))} <span class="muted">${esc(t('(what PLAY passes to the game)'))}</span></h3>
        <input class="input mono" id="advanced-options" type="text" data-option="advanced" spellcheck="false"
          autocomplete="off" value="${esc(config.launch.advanced ?? '')}" placeholder="LEONIDA_NAME=value; LEONIDA_OTHER=1"
          title="${esc(t('LEONIDA_* variables for the runtime, as NAME=value separated by ;. Only when someone asks you to.'))}" />
        ${wrong.length ? `<p class="field-error">${esc(t('Not passed (not NAME=value with a LEONIDA_ name): {parts}', { parts: wrong.join('; ') }))}</p>` : ''}
      </div>`
  }
  if (engineHtml) {
    sections += `
      <div class="adv-section">
        <h3 class="adv-section-title">${esc(t('Engine & Performance Tuning'))}</h3>
        <div class="flat-rows">${engineHtml}</div>
      </div>`
  }
  if (overridesHtml) {
    sections += `
      <div class="adv-section">
        <h3 class="adv-section-title">${esc(t('Overrides & Entitlements'))}</h3>
        <div class="flat-rows">${overridesHtml}</div>
      </div>`
  }
  if (untestedGroupsHtml) {
    const isOpen = words.length > 0 || untestedOpen
    sections += `
      <details class="card adv-disclosure" id="advanced-disclosure"${isOpen ? ' open' : ''}>
        <summary>
          <span class="card-head-left">
            <span class="card-title">${esc(t('Untested Title Graphics'))}</span>
            <span class="card-subtitle">${esc(t('{n} raw engine settings · host effect untested', { n: untestedCount }))}</span>
          </span>
          <span class="chevron">${icons.chevron}</span>
        </summary>
        ${untestedGroupsHtml}
      </details>`
  }

  host.innerHTML = `
    <div class="adv-search-row">
      <div class="search-wrap">
        <span class="search-icon">${icons.search}</span>
        <input type="text" class="input" id="setting-search" value="${esc(search)}"
          placeholder="${esc(t('Filter advanced & engine settings…'))}" autocomplete="off" spellcheck="false" aria-label="${esc(t('Filter advanced settings'))}">
        <button type="button" class="search-clear" id="search-clear" data-action="clear-search" aria-label="${esc(t('Clear search'))}"${search ? '' : ' hidden'}>${icons.close}</button>
      </div>
      <button type="button" class="btn sm ghost" data-action="reload-settings" title="${esc(t('Reload settings.ini from disk'))}">
        ${icons.refresh}<span>${esc(t('Reload INI'))}</span>
      </button>
    </div>
    ${sections || `<div class="empty-state">${esc(t('No advanced settings match “{search}”.', { search: search.trim() }))}</div>`}`
}

/** How many settings of a settings tab differ from their default (null: the tab has no such count). */
function settingsTabModifiedCount(id: SettingsTab): number | null {
  const counted = (keys: string[]): number =>
    keys.filter(key => (definitions.has(key) || launchFields.some(f => f.key === key)) && isFieldModified(key)).length
  switch (id) {
    case 'graphics':
      return counted([...graphicsTabFields, ...postfxFields])
    case 'upscaling':
      return counted(upscalingTabFields)
    case 'game':
      return counted(gameTabLaunchFields)
    case 'advanced':
      return (
        counted([...advancedEngineFields, ...advancedOverrideFields]) +
        [...definitions.values()].filter(def => def.advanced && !def.launchOnly && isTitleModified(def.key)).length +
        ((config.launch.advanced ?? '').trim() ? 1 : 0)
      )
    default:
      return null
  }
}

function updateSettingsTabCounts(): void {
  for (const item of settingsTabs) {
    const host = el('settings-count-' + item.id)
    if (!host) continue
    const n = settingsTabModifiedCount(item.id)
    host.textContent = n == null ? '' : String(n)
  }
}

/** The page head's buttons for the current page (Settings: save state and reset; PC Setup: recheck and fix all). */
function renderPageActions(): string {
  if (tab === 'Settings') {
    return `
      <span class="sync-pill" id="settings-sync-pill"><span class="dot ok"></span><span>${esc(t('Auto-saved'))}</span></span>
      <button type="button" class="btn" id="reset-tab-btn" data-action="reset-tab">${icons.revert}<span>${esc(t('Reset tab'))}</span></button>`
  }
  if (tab === 'Setup') {
    const fixable = setupChecks.filter(c => c.fix && c.id !== 'gpu' && c.id !== 'driver')
    return `
      <button type="button" class="btn" data-action="setup-recheck"${setupLoading ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('Recheck'))}</span></button>
      <button type="button" class="btn primary" data-action="setup-apply-all"${!fixable.length || setupBusy || setupLoading ? ' disabled' : ''}>
        <span>${esc(fixable.length ? t('Fix all ({n})', { n: fixable.length }) : t('Nothing to fix'))}</span>
      </button>`
  }
  return ''
}

function renderSettings(): string {
  return `
    <div class="settings-split">
      <nav class="sub-nav" role="tablist" aria-orientation="vertical" aria-label="${esc(t('Settings categories'))}">
        ${settingsTabs
          .map(
            item => `<button type="button" class="sub-tab" role="tab" data-settings-tab="${item.id}" aria-selected="${settingsTab === item.id}">
              <span>${esc(item.label)}</span><span class="mono sub-count" id="settings-count-${item.id}"></span>
            </button>`,
          )
          .join('')}
        <p class="sub-note">${esc(t('The number counts the modified settings; a dot marks them in the list.'))}</p>
      </nav>
      <div class="settings-content" id="settings-content"></div>
    </div>`
}

function syncSliderInPlace(key: string): void {
  const current = settingValue(key)
  const slider = document.querySelector<HTMLInputElement>(`input[data-slider="${CSS.escape(key)}"]`)
  if (!slider) return
  const sl = formatSliderReadout(key, current)
  slider.value = String(sl.index)
  slider.style.setProperty('--fill', `${sl.pct}%`)
  slider.classList.toggle('is-default', sl.isDefault)
  const readout = el('slider-readout-' + key)
  if (readout) {
    readout.textContent = sl.text
    readout.classList.toggle('is-default', sl.isDefault)
  }
  const row = slider.closest<HTMLElement>('.setting-row')
  if (row) row.classList.toggle('is-modified', isTitleModified(key))
}

function refreshSettingsViewPreservingFocus(): void {
  if (tab === 'Play') {
    updateQuickGraphics()
    return
  }
  if (tab !== 'Settings') return
  const activeEl = document.activeElement
  const activeKey =
    activeEl instanceof HTMLElement
      ? activeEl.id || activeEl.dataset.segKey || activeEl.dataset.option || activeEl.dataset.setting
      : undefined
  const activeSegVal = activeEl instanceof HTMLElement ? activeEl.dataset.segValue : undefined
  drawSettingsTabContent()
  if (activeKey) {
    const nextFocus = activeSegVal
      ? document.querySelector<HTMLElement>(
          `button[data-seg-key="${CSS.escape(activeKey)}"][data-seg-value="${CSS.escape(activeSegVal)}"]`,
        )
      : el(activeKey)
    nextFocus?.focus({ preventScroll: true })
  }
}

/* ============================================================================
 * RUNTIMES VIEW
 * ============================================================================ */

function runtimeFolderFor(pkg: Package): string {
  const root = leonidaRootDir()
  if (!root) return ''
  return pkg.folder ? `${root}\\${pkg.folder}` : root
}

function renderRuntimeBadgeHtml(status: string): string {
  if (status === 'Verified') return `${icons.shieldCheck}<span>${esc(t('SHA-256 Verified'))}</span>`
  if (status === 'Downloading') return `<span class="dot live"></span><span>${esc(t('Downloading'))}</span>`
  if (status === 'Installed') return `<span class="dot warn"></span><span>${esc(t('Hash Mismatch'))}</span>`
  return `<span class="dot hollow"></span><span>${esc(t('Missing'))}</span>`
}

function renderRuntimes(): string {
  const root = leonidaRootDir()
  const missingCount = packages.filter(p => p.status === 'Missing').length
  const verifiedCount = packages.filter(p => p.status === 'Verified').length
  const canInstallAll = missingCount > 0 && !!config.paths.leonidaExe

  const listHtml = packages.length
    ? packages
        .map(pkg => {
          const isDownloading = runtimeBusy && runtimeProgress?.id === pkg.id
          const status = isDownloading ? 'Downloading' : pkg.status
          const installLabel = pkg.status === 'Installed' ? t('Repair') : t('Install')
          const highlight = runtimeHighlights[pkg.id]
          const folderDisp = pkg.folder ? `${pkg.folder}\\` : '.\\'
          const dotCls =
            status === 'Verified'
              ? 'ok'
              : status === 'Downloading'
                ? 'live'
                : status === 'Installed'
                  ? 'warn'
                  : 'hollow'
          const missingNote = pkg.missing.length ? t('Missing: {files}', { files: pkg.missing.join(', ') }) : ''
          const mismatchNote = pkg.mismatched.length ? t('SHA-256 differs: {files}', { files: pkg.mismatched.join(', ') }) : ''

          return `
            <article class="runtime-row">
              <div class="runtime-info">
                <div class="runtime-title-line">
                  <span class="dot ${dotCls}" id="rt-dot-${esc(pkg.id)}"></span>
                  <h2 class="runtime-title">${esc(t(pkg.title))}</h2>
                  ${highlight ? `<span class="runtime-tag">${esc(highlight)}</span>` : ''}
                  <span class="runtime-folder-tag">${esc(folderDisp)}</span>
                </div>
                <p class="runtime-detail">${esc(t(pkg.detail))}</p>
                ${missingNote ? `<p class="runtime-files-note">${esc(missingNote)}</p>` : ''}
                ${mismatchNote ? `<p class="runtime-files-note">${esc(mismatchNote)}</p>` : ''}
              </div>
              <div class="runtime-actions">
                <span class="verify-badge" id="badge-${esc(pkg.id)}" data-status="${esc(status)}">${renderRuntimeBadgeHtml(status)}</span>
                ${
                  pkg.status !== 'Verified'
                    ? `<button type="button" class="btn sm primary" data-runtime="${esc(pkg.id)}" data-unavailable="${!config.paths.leonidaExe}">${icons.download}<span>${esc(installLabel)}</span></button>`
                    : ''
                }
                <button type="button" class="btn sm" data-runtime="import" data-package="${esc(pkg.id)}" data-unavailable="${!config.paths.leonidaExe}" title="${esc(t('Import local verified files'))}">
                  ${icons.upload}<span>${esc(t('Import'))}</span>
                </button>
                <button type="button" class="btn sm ghost" data-open-runtime-folder="${esc(pkg.id)}" ${!root ? 'disabled' : ''} title="${esc(t('Open {folder}', { folder: runtimeFolderFor(pkg) || t('runtime folder') }))}">
                  ${icons.folder}<span>${esc(t('Folder'))}</span>
                </button>
              </div>
              <div class="runtime-progress-slot" id="progress-${esc(pkg.id)}" hidden>
                <div class="runtime-progress-meta">
                  <span id="progress-label-${esc(pkg.id)}"></span>
                  <span id="progress-pct-${esc(pkg.id)}"></span>
                </div>
                <div class="progress-track indeterminate" id="progress-track-${esc(pkg.id)}">
                  <div class="progress-fill" id="progress-fill-${esc(pkg.id)}"></div>
                </div>
              </div>
            </article>`
        })
        .join('')
    : `<div class="empty-state">${esc(runtimeLoading ? t('Verifying local runtime SHA-256 digests…') : t('Configure leonida.exe first to inspect runtimes.'))}</div>`

  return `
    <div class="runtimes-stack">
      <section class="runtimes-header-bar">
        <div class="runtimes-summary">
          <div class="runtimes-summary-top">
            <span class="card-title">${esc(t('Verified Runtimes & MFG-Unlocker'))}</span>
            <span class="readiness-pill">
              <span class="dot ${verifiedCount === packages.length && packages.length > 0 ? 'ok' : 'warn'}"></span>
              <span>${esc(t('{verified}/{total} Verified', { verified: verifiedCount, total: packages.length || 8 }))}</span>
            </span>
          </div>
          <div class="runtimes-dir">
            <span class="runtimes-dir-text" title="${esc(root || t('Not configured'))}">${esc(root || t('Configure leonida.exe to set runtime directory'))}</span>
            ${root ? `<button type="button" class="btn sm icon-only ghost" data-action="copy-runtime-dir" title="${esc(t('Copy runtime folder path'))}" aria-label="${esc(t('Copy runtime folder path'))}">${icons.copy}</button>` : ''}
          </div>
        </div>
        <div class="runtimes-top-actions">
          <button type="button" class="btn sm" data-action="refresh-runtimes"${runtimeLoading ? ' disabled' : ''}>
            ${icons.refresh}<span>${esc(t('Recheck'))}</span>
          </button>
          <button type="button" class="btn sm" data-open-runtime-folder="" ${!root ? 'disabled' : ''}>
            ${icons.folder}<span>${esc(t('Open Folder'))}</span>
          </button>
          <button type="button" class="btn primary" data-runtime="all" data-unavailable="${!canInstallAll}">
            ${icons.download}<span>${esc(missingCount > 0 ? t('Install All Missing ({n})', { n: missingCount }) : t('All Runtimes Verified'))}</span>
          </button>
        </div>
      </section>

      <section class="card" id="runtime-list" aria-label="${esc(t('Runtime packages'))}">
        ${listHtml}
      </section>
    </div>`
}

function drawRuntimeProgress(): void {
  for (const pkg of packages) {
    const slot = el('progress-' + pkg.id)
    const badge = el('badge-' + pkg.id)
    const dot = el('rt-dot-' + pkg.id)
    if (!slot || !badge) continue

    const update = runtimeProgress
    if (runtimeBusy && update?.id === pkg.id) {
      slot.hidden = false
      badge.dataset.status = 'Downloading'
      badge.innerHTML = renderRuntimeBadgeHtml('Downloading')
      if (dot) dot.className = 'dot live'

      const labelEl = el('progress-label-' + pkg.id)
      const pctEl = el('progress-pct-' + pkg.id)
      const track = el('progress-track-' + pkg.id)
      const fill = el('progress-fill-' + pkg.id)

      const sizeText = update.total
        ? `${formatBytes(update.bytes)} / ${formatBytes(update.total)}`
        : update.bytes > 0
          ? formatBytes(update.bytes)
          : ''
      if (labelEl) labelEl.textContent = sizeText ? `${update.message} · ${sizeText}` : update.message

      const hasTotal = update.total != null && update.total > 0
      const pct = hasTotal ? Math.min(100, Math.round((Math.min(update.bytes, update.total!) / update.total!) * 100)) : null
      if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
      if (track && fill) {
        track.classList.toggle('indeterminate', !hasTotal)
        fill.style.width = pct != null ? `${pct}%` : '34%'
      }
    } else {
      slot.hidden = true
      badge.dataset.status = pkg.status
      badge.innerHTML = renderRuntimeBadgeHtml(pkg.status)
      if (dot) {
        dot.className = 'dot ' + (pkg.status === 'Verified' ? 'ok' : pkg.status === 'Installed' ? 'warn' : 'hollow')
      }
    }
  }
}

/* ============================================================================
 * CONSOLE VIEW
 * ============================================================================ */

function filteredLogs(): StoredLogLine[] {
  if (logFilter === 'all') return logLines
  return logLines.filter(line => line.category === logFilter)
}

function logFilterCounts(): { all: number; game: number; shaders: number } {
  let game = 0
  let shaders = 0
  for (const line of logLines) {
    if (line.category === 'shaders') shaders++
    else game++
  }
  return { all: logLines.length, game, shaders }
}

function formatPlainLog(line: StoredLogLine): string {
  return `[${line.timestamp}] [${line.source}] ${line.text}\n`
}

function createLogRowElement(line: StoredLogLine): HTMLDivElement {
  const row = document.createElement('div')
  row.className = 'log-row'
  row.dataset.source = line.source

  const time = document.createElement('span')
  time.className = 'log-time'
  time.textContent = line.timestamp

  const src = document.createElement('span')
  src.className = 'log-src'
  src.textContent = line.source === 'stdout' ? 'OUT' : line.source === 'stderr' ? 'ERR' : 'SYS'

  const msg = document.createElement('span')
  msg.className = 'log-msg'
  msg.textContent = line.text

  row.append(time, src, msg)
  return row
}

function updateConsoleFilterCounts(): void {
  const counts = logFilterCounts()
  const cAll = el('log-count-all')
  const cGame = el('log-count-game')
  const cShaders = el('log-count-shaders')
  if (cAll) cAll.textContent = String(counts.all)
  if (cGame) cGame.textContent = String(counts.game)
  if (cShaders) cShaders.textContent = String(counts.shaders)
  if (tab === 'Console') {
    const meta = el('topbar-meta')
    if (meta) meta.textContent = getTopbarSubtitle()
  }
}

function renderConsole(): string {
  const counts = logFilterCounts()
  return `
    <div class="console-shell">
      <div class="console-toolbar">
        <div class="pill-bar" role="group" aria-label="${esc(t('Console output filter'))}">
          <button type="button" class="filter-pill" data-log-filter="all" aria-pressed="${logFilter === 'all'}">
            <span>${esc(t('All'))}</span><span class="filter-pill-count" id="log-count-all">${counts.all}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="game" aria-pressed="${logFilter === 'game'}">
            <span>${esc(t('Game'))}</span><span class="filter-pill-count" id="log-count-game">${counts.game}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="shaders" aria-pressed="${logFilter === 'shaders'}">
            <span>${esc(t('Shaders'))}</span><span class="filter-pill-count" id="log-count-shaders">${counts.shaders}</span>
          </button>
        </div>
        <div class="console-actions">
          <button type="button" class="filter-pill" id="toggle-autoscroll" data-action="toggle-autoscroll" aria-pressed="${autoScroll}">
            <span>${esc(t('Auto-scroll'))}</span>
          </button>
          <button type="button" class="btn sm" id="copy-logs-btn" data-action="copy-logs">${icons.copy}<span>${esc(t('Copy'))}</span></button>
          <button type="button" class="btn sm" data-action="clear-logs">${esc(t('Clear'))}</button>
          <button type="button" class="btn sm" data-action="open-logs">${icons.folder}<span>${esc(t('Open Logs Folder'))}</span></button>
        </div>
      </div>
      <div class="console-surface">
        <div class="console-output" id="log-console" role="log" aria-label="${esc(t('Process output'))}" tabindex="0"></div>
        <button type="button" class="btn sm primary jump-latest" id="jump-latest" data-action="jump-latest" hidden>${esc(t('Jump to latest'))}</button>
      </div>
    </div>`
}

function appendConsoleLines(lines: StoredLogLine[], reset = false): void {
  const output = el('log-console')
  if (!output) return

  const matching = logFilter === 'all' ? lines : lines.filter(l => l.category === logFilter)

  if (reset) {
    output.replaceChildren()
    if (!matching.length) {
      const emptyText =
        logFilter === 'all'
          ? t('No output yet. Launch the game or prepare shaders to stream live logs.')
          : logFilter === 'game'
            ? t('No game output yet. Launch the game or prepare shaders to stream live logs.')
            : t('No shaders output yet. Launch the game or prepare shaders to stream live logs.')
      output.innerHTML = `<div class="console-empty">${esc(emptyText)}</div>`
      return
    }
  } else {
    if (!matching.length) return
    const empty = output.querySelector('.console-empty')
    if (empty) empty.remove()
  }

  const fragment = document.createDocumentFragment()
  for (const line of matching) fragment.append(createLogRowElement(line))
  output.append(fragment)

  while (output.childElementCount > MAX_LOG_LINES) {
    output.firstElementChild?.remove()
  }

  if (autoScroll) {
    output.scrollTop = output.scrollHeight
    const jump = el('jump-latest')
    if (jump) jump.hidden = true
  }
}

/* ============================================================================
 * PALETTE STUDIO (Slide-over Drawer)
 * ============================================================================ */

function setPaletteOpen(next: boolean): void {
  paletteOpen = next
  const drawer = el('palette-drawer')
  const backdrop = el('drawer-backdrop')
  const trigger = el('palette-trigger')
  if (drawer) {
    drawer.classList.toggle('open', next)
    drawer.setAttribute('aria-hidden', String(!next))
  }
  if (backdrop) backdrop.classList.toggle('open', next)
  if (trigger) trigger.setAttribute('aria-expanded', String(next))

  if (next) {
    drawPaletteDrawer()
    window.setTimeout(() => {
      drawer?.querySelector<HTMLElement>('button, input')?.focus()
    }, 50)
  } else {
    trigger?.focus()
  }
}

function drawPaletteDrawer(): void {
  const body = el('palette-drawer-body')
  const resetBtn = el<HTMLButtonElement>('palette-reset-btn')
  if (!body) return

  const activePreset = detectActivePreset(config.theme)
  const custom = hasCustomTokenOverrides(config.theme)
  const resolved = resolveEffectiveTokens(config.theme)

  const presetsHtml = PALETTE_PRESETS.map(preset => {
    const isPressed = preset.id === activePreset && !custom
    return `
      <button type="button" class="preset-card" data-preset="${preset.id}" aria-pressed="${isPressed}">
        <span class="preset-card-left">
          <span class="preset-chip" aria-hidden="true">
            <span style="background:${preset.tokens.bg}"></span>
            <span style="background:${preset.tokens.surface}"></span>
            <span style="background:${preset.tokens.accent}"></span>
          </span>
          <span>
            <span class="preset-name">${esc(preset.name)}</span><br>
            <span class="preset-tagline">${esc(preset.tagline)}</span>
          </span>
        </span>
        <span class="preset-check">${icons.check}</span>
      </button>`
  }).join('')

  const coreHtml = CORE_TOKEN_KEYS.map(key => {
    const meta = THEME_TOKENS.find(t => t.key === key)!
    const val = resolved[key]
    return `
      <div class="swatch-field">
        <span class="swatch-field-label">${esc(meta.label)}</span>
        <div class="swatch-input-row">
          <input type="color" class="swatch-picker" data-swatch-picker="${key}" value="${val}" aria-label="${esc(t('{name} color picker', { name: meta.label }))}">
          <input type="text" class="swatch-hex" data-swatch-hex="${key}" value="${val}" maxlength="7" spellcheck="false" aria-label="${esc(t('{name} hex', { name: meta.label }))}">
        </div>
      </div>`
  }).join('')

  const allTokensHtml = THEME_TOKENS.map(meta => {
    const val = resolved[meta.key]
    return `
      <div class="token-row">
        <span class="token-row-label" title="--${meta.key}">${esc(meta.label)}</span>
        <input type="color" class="swatch-picker" data-swatch-picker="${meta.key}" value="${val}" aria-label="${esc(t('{name} color picker', { name: meta.label }))}">
        <input type="text" class="swatch-hex" data-swatch-hex="${meta.key}" value="${val}" maxlength="7" spellcheck="false" aria-label="${esc(t('{name} hex', { name: meta.label }))}">
      </div>`
  }).join('')

  body.innerHTML = `
    <div>
      <div class="drawer-section-label">${esc(t('Color Presets'))}</div>
      <div class="preset-list">${presetsHtml}</div>
    </div>
    <div>
      <div class="drawer-section-label">${esc(t('Quick Swatches'))}</div>
      <div class="swatch-grid">${coreHtml}</div>
    </div>
    <details class="tokens-disclosure" id="palette-tokens-disclosure"${tokensOpen ? ' open' : ''}>
      <summary>
        <span>${esc(t('All 14 CSS Tokens'))}</span>
        <span class="chevron">${icons.chevron}</span>
      </summary>
      <div class="token-list">${allTokensHtml}</div>
    </details>`

  if (resetBtn) {
    resetBtn.textContent = custom ? t('Reset Overrides') : t('Reset Default')
    resetBtn.disabled = !custom && activePreset === 'mandy'
  }
}

function applyTokenColorChange(tokenKey: string, hexValue: string, fromCoreAccent = false): void {
  const normalized = normalizeHex(hexValue)
  if (!isValidHex(normalized)) return

  if (detectActivePreset(config.theme) === 'ink') {
    const inkTokens = getPreset('ink').tokens
    config.theme.colors = { ...inkTokens, ...config.theme.colors }
  }

  config.theme.colors[tokenKey] = normalized

  if (fromCoreAccent && tokenKey === 'accent') {
    const autoInk = contrastInkForHex(normalized)
    config.theme.colors['accent-fg'] = autoInk
    for (const input of document.querySelectorAll<HTMLInputElement>(
      `[data-swatch-picker="accent-fg"], [data-swatch-hex="accent-fg"]`,
    )) {
      input.value = autoInk
      input.removeAttribute('aria-invalid')
    }
  }

  for (const input of document.querySelectorAll<HTMLInputElement>(
    `[data-swatch-picker="${CSS.escape(tokenKey)}"], [data-swatch-hex="${CSS.escape(tokenKey)}"]`,
  )) {
    if (document.activeElement !== input) input.value = normalized
    input.removeAttribute('aria-invalid')
  }

  applyThemeToDocument(config.theme)
  updatePaletteTrigger()

  const activePreset = detectActivePreset(config.theme)
  const custom = hasCustomTokenOverrides(config.theme)
  for (const btn of document.querySelectorAll<HTMLButtonElement>('.preset-card[data-preset]')) {
    btn.setAttribute('aria-pressed', String(btn.dataset.preset === activePreset && !custom))
  }
  const resetBtn = el<HTMLButtonElement>('palette-reset-btn')
  if (resetBtn) {
    resetBtn.textContent = custom ? t('Reset Overrides') : t('Reset Default')
    resetBtn.disabled = !custom && activePreset === 'mandy'
  }

  scheduleColorSave()
}

/* ============================================================================
 * Main View Renderer
 * ============================================================================ */

function renderPane(): void {
  const canvas = el('canvas')
  const pane = el('pane')
  if (!canvas || !pane) return

  canvas.classList.toggle('is-console', tab === 'Console')
  canvas.classList.toggle('is-play', tab === 'Play')
  pane.setAttribute('aria-labelledby', 'tab-' + tab)
  const actions = el('page-actions')
  if (actions) actions.innerHTML = renderPageActions()

  switch (tab) {
    case 'Play':
      pane.innerHTML = renderPlay()
      break
    case 'Setup':
      pane.innerHTML = renderSetup()
      updateFileCheckProgress()
      break
    case 'Settings':
      pane.innerHTML = renderSettings()
      drawSettingsTabContent()
      break
    case 'Runtimes':
      pane.innerHTML = renderRuntimes()
      drawRuntimeProgress()
      break
    case 'Console':
      pane.innerHTML = renderConsole()
      appendConsoleLines(logLines, true)
      wireConsoleScroll()
      break
  }

  updateChrome()
}

function wireConsoleScroll(): void {
  const output = el('log-console')
  if (!output) return
  output.addEventListener('scroll', () => {
    const atBottom = output.scrollHeight - output.scrollTop - output.clientHeight < 36
    const jump = el('jump-latest')
    if (!atBottom && autoScroll) {
      autoScroll = false
      const btn = el('toggle-autoscroll')
      if (btn) btn.setAttribute('aria-pressed', 'false')
      if (jump) jump.hidden = false
    } else if (atBottom && !autoScroll) {
      if (jump) jump.hidden = true
    }
  })
}

/* ============================================================================
 * Backend Data Sync & IPC Actions
 * ============================================================================ */

async function refreshReady(): Promise<void> {
  const allKeys: (keyof Paths)[] = ['gameDir', 'leonidaExe', 'dataDir', 'cacheDir', 'bindings', 'shaderReplace']
  const requiredKeys: (keyof Paths)[] = ['gameDir', 'leonidaExe', 'dataDir', 'cacheDir']
  const snapshot = allKeys.map(k => config.paths[k])

  const results = await Promise.allSettled(
    allKeys.map((key, i) => invoke<void>('check_path', { key, path: snapshot[i] })),
  )

  if (allKeys.some((k, i) => config.paths[k] !== snapshot[i])) return

  const wasReady = ready
  allKeys.forEach((key, i) => {
    const field = pathFields.find(f => f.key === key)!
    const raw = snapshot[i]
    const res = results[i]
    if (res.status === 'fulfilled') {
      if (field.optional && !raw) {
        pathStates[key] = { state: 'optional', detail: key === 'shaderReplace' ? t('Auto') : t('Optional') }
      } else {
        pathStates[key] = { state: 'ok', detail: field.optional ? t('Active') : t('Ready') }
      }
    } else {
      const reason = String(res.reason ?? t('Invalid path'))
      pathStates[key] = {
        state: raw ? 'error' : 'missing',
        detail: raw ? reason : t('Not set'),
      }
    }
  })

  ready = requiredKeys.every(k => pathStates[k].state === 'ok')
  if (tab === 'Play' && (wasReady !== ready || !ready)) {
    renderPane()
  } else if (tab === 'Play') {
    updateFactsBar()
    updateChrome()
  } else if (tab === 'Settings' && (settingsTab === 'game' || settingsTab === 'advanced')) {
    drawSettingsTabContent()
    updateChrome()
  } else {
    updateChrome()
  }
}

async function refreshSettings(report = false): Promise<void> {
  if (savingCount > 0 || Object.keys(pendingSettingWrites).length > 0 || !config.paths.dataDir) return
  const request = ++settingsRequest
  try {
    const snapshot = await invoke<Values>('load_settings', { dataDir: config.paths.dataDir })
    if (request !== settingsRequest) return
    const changed = JSON.stringify(snapshot) !== JSON.stringify(values)
    values = snapshot
    if (changed) {
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') refreshSettingsViewPreservingFocus()
    }
    if (report) setNotice(t('Reloaded settings.ini from disk.'))
  } catch (error) {
    if (report && request === settingsRequest) setNotice(error, true)
  }
}

async function changePath(key: keyof Paths | 'mfgUnlocker', value: string): Promise<void> {
  const previous = key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]
  if (value === previous) return
  const input = el<HTMLInputElement>('path-' + key)
  try {
    await invoke<void>('check_path', { key, path: value })
    if (key === 'dataDir') await flushSettingWrites()
    if (key === 'mfgUnlocker') config.launch.mfgUnlocker = value
    else config.paths[key] = value
    if (input) input.value = input.title = value
    setNotice()
    await saveConfig(key === 'mfgUnlocker' ? t('Custom MFG DLL') : pathFields.find(f => f.key === key)?.label)

    if (key === 'dataDir') {
      settingsRequest++
      values = {}
      await refreshSettings()
    }
    if (key === 'bindings' || key === 'gameDir') {
      bindingsState = undefined
      await refreshBindings()
    }
    if (key === 'leonidaExe') {
      packages = []
      runtimesChecked = false
      autoRuntimesTried = false
      runtimeRequest++
      void refreshRuntimes(tab === 'Runtimes').then(autoInstallRuntimes)
    }
    if (tab === 'Settings') drawSettingsTabContent()
    await refreshReady()
  } catch (error) {
    if (input && (key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]) === previous) {
      input.value = previous
    }
    setNotice(error, true)
  }
}

async function pickPath(key: keyof Paths | 'mfgUnlocker'): Promise<void> {
  const field = pathFields.find(f => f.key === key)
  const ext = key === 'mfgUnlocker' ? 'dll' : field?.ext
  const current = key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]
  const chosen = await open({
    title: t('Select {what}', { what: field?.label ?? t('MFG-Unlocker DLL') }),
    directory: !ext,
    multiple: false,
    defaultPath: current || undefined,
    filters: ext ? [{ name: t('{ext} files', { ext: ext.toUpperCase() }), extensions: [ext] }] : undefined,
  })
  if (typeof chosen === 'string') await changePath(key, chosen)
}

async function launchProcess(kind: ProcessKind, diagnostic = false): Promise<void> {
  if (isBusyProcess() || runtimeBusy) return
  // A recommend answer may be writing the settings file the game reads: PLAY waits for it.
  if (kind === 'play' && (!ready || recommendBusy)) return
  diagnosticArmed = diagnostic && kind === 'play'
  starting = true
  resetLiveMetrics(kind)
  updateChrome()
  setNotice()

  try {
    await flushSettingWrites()
    await Promise.all([configQueue, settingsQueue])
    await invoke<void>('start_process', { config, kind, changes: {}, diagnostic: diagnosticArmed })
  } catch (error) {
    telemetry.startedAt = null
    setNotice(error, true)
  } finally {
    // One run only: from here the marker follows the running start (process.diagnostic).
    diagnosticArmed = false
    starting = false
    updateChrome()
    if (tab === 'Setup') renderPane()
  }
}

async function stopProcess(): Promise<void> {
  if (stopping || !process?.active) return
  stopping = true
  updateChrome()
  try {
    await invoke<void>('stop_process')
  } catch (error) {
    stopping = false
    setNotice(error, true)
    updateChrome()
  }
}

async function refreshRuntimes(rerender = true): Promise<void> {
  const request = ++runtimeRequest
  runtimeLoading = true
  if (rerender && tab === 'Runtimes') renderPane()
  try {
    const next = await invoke<Package[]>('runtime_status', { leonidaExe: config.paths.leonidaExe })
    if (request === runtimeRequest) {
      packages = next
      runtimesChecked = true
    }
  } catch (error) {
    if (request === runtimeRequest && rerender) setNotice(error, true)
  } finally {
    if (request === runtimeRequest) {
      runtimeLoading = false
      if (tab === 'Runtimes') renderPane()
      else if (tab === 'Play') {
        updateQuickGraphics()
        updateFactsBar()
      } else if (tab === 'Settings' && settingsTab === 'upscaling') {
        drawSettingsTabContent()
        updateChrome()
      } else {
        updateChrome()
      }
    }
  }
}

/** The runtimes this PC lacks, installed by themselves once a session: no page to open. DLSS, Streamline and
 *  MFG only on an NVIDIA card; the others (Agility SDK, SDL, FSR) everywhere. A failure leaves a notice. */
async function autoInstallRuntimes(): Promise<void> {
  if (autoRuntimesTried || !config.paths.leonidaExe || runtimeBusy || !runtimesChecked) return
  autoRuntimesTried = true
  const nvidia = isNvidiaGpu()
  const ids = packages
    .filter(p => p.status === 'Missing' && (nvidia || !/^(dlss|streamline|mfg)/.test(p.id)) && (p.id !== 'mfg' || isRtx20or30()))
    .map(p => p.id)
  if (ids.length) await installRuntimeIds(ids)
}

async function installRuntimeIds(ids: string[]): Promise<void> {
  if (runtimeBusy || isBusyProcess() || !config.paths.leonidaExe || !ids.length) return
  runtimeBusy = true
  runtimeRequest++
  runtimeLoading = false
  setNotice()
  updateChrome()

  try {
    const leonidaExe = config.paths.leonidaExe
    for (const id of ids) {
      runtimeProgress = { id, message: t('Installing {id}…', { id }), bytes: 0, total: null }
      updateChrome()
      drawRuntimeProgress()
      packages = await invoke<Package[]>('install_runtimes', { leonidaExe, id })
    }
    runtimesChecked = true
    setNotice(t('Runtimes installed and verified.'))
  } catch (error) {
    setNotice(error, true)
    await refreshRuntimes(false)
  } finally {
    runtimeBusy = false
    runtimeProgress = undefined
    if (tab === 'Runtimes') renderPane()
    else if (tab === 'Play') {
      updateQuickGraphics()
      updateFactsBar()
    } else if (tab === 'Settings') {
      drawSettingsTabContent()
      updateChrome()
    } else {
      updateChrome()
    }
  }
}

async function runRuntimeAction(act: string, id?: string): Promise<void> {
  if (runtimeBusy || isBusyProcess() || !config.paths.leonidaExe) return
  let files: string[] = []
  if (act === 'import') {
    const selection = await open({
      title: t('Import runtime files'),
      multiple: true,
      filters: [{ name: t('Runtime files'), extensions: ['dll', 'zip', 'nupkg', 'txt'] }],
    })
    files = Array.isArray(selection) ? selection : selection ? [selection] : []
    if (!files.length || runtimeBusy || isBusyProcess()) return
  }

  runtimeBusy = true
  runtimeRequest++
  runtimeLoading = false
  runtimeProgress = {
    id: id ?? (act === 'all' ? '' : act),
    message: t('Preparing…'),
    bytes: 0,
    total: null,
  }
  updateChrome()
  drawRuntimeProgress()
  setNotice()

  try {
    const leonidaExe = config.paths.leonidaExe
    packages =
      act === 'import'
        ? await invoke<Package[]>('import_runtime', { leonidaExe, id, files })
        : await invoke<Package[]>('install_runtimes', { leonidaExe, id: act === 'all' ? null : act })
    runtimesChecked = true
    setNotice(act === 'import' ? t('Verified and imported runtime files.') : t('Runtime installation complete.'))
  } catch (error) {
    setNotice(error, true)
    await refreshRuntimes(false)
  } finally {
    runtimeBusy = false
    runtimeProgress = undefined
    if (tab === 'Runtimes') renderPane()
    else if (tab === 'Play') {
      updateQuickGraphics()
      updateFactsBar()
    } else if (tab === 'Settings') {
      drawSettingsTabContent()
      updateChrome()
    } else {
      updateChrome()
    }
  }
}

async function openRuntimeFolderDialog(pkgId: string): Promise<void> {
  const root = leonidaRootDir()
  if (!root) return
  const pkg = packages.find(p => p.id === pkgId)
  const targetDir = pkg && pkg.status !== 'Missing' && pkg.folder ? `${root}\\${pkg.folder}` : root
  try {
    await open({
      title: pkg ? `${t(pkg.title)} — ${targetDir}` : `${t('Runtime Directory')} — ${root}`,
      directory: true,
      multiple: false,
      defaultPath: targetDir,
    })
  } catch {
    await open({
      title: `${t('Runtime Directory')} — ${root}`,
      directory: true,
      multiple: false,
      defaultPath: root,
    })
  }
}

/* ============================================================================
 * Settings Mutation & Presets
 * ============================================================================ */

/** Saves the launcher's Language; the window shows it after a reload (the texts are read when the page loads). */
function setLanguage(value: string): void {
  config.language = LANGUAGES.some(([code]) => code === value) ? value : ''
  rememberLanguage(config.language)
  const name = LANGUAGES.find(([code]) => code === config.language)?.[1] ?? t('Auto')
  void saveConfig(`${t('Language')}: ${name}`).catch(() => undefined)
  refreshSettingsViewPreservingFocus()
}

function setLaunchOptionValue(key: keyof LaunchOptions, value: string | boolean | number | null): void {
  Object.assign(config.launch, { [key]: value })
  if (key === 'useMfgUnlocker') void refreshFgTools()
  const field = launchFields.find(f => f.key === key)
  const label = key === 'resolution' ? t('Resolution') : field?.label ?? key
  const valStr =
    typeof value === 'boolean'
      ? value ? t('On') : t('Off')
      : value == null
        ? t('Default')
        : formatChoiceLabel(String(value))
  void saveConfig(`${label}: ${valStr}`).catch(() => undefined)
  refreshSettingsViewPreservingFocus()
}

/** The parts of the advanced options that are not passed (process.rs parse_advanced, Mandy's rules): not
 *  NAME=value, a NAME that is not LEONIDA_ then 1-64 of A-Z 0-9 _, or a value with a double quote. */
function advancedWrongParts(text: string): string[] {
  const wrong: string[] = []
  for (const raw of text.split(/[;\r\n]+/)) {
    const part = raw.trim()
    if (!part) continue
    const at = part.indexOf('=')
    const name = at < 0 ? part : part.slice(0, at).trim()
    let value = at < 0 ? '' : part.slice(at + 1).trim()
    if (value.length >= 2 && value[0] === value[value.length - 1] && (value[0] === '"' || value[0] === "'")) value = value.slice(1, -1)
    if (at < 0 || !/^LEONIDA_[A-Z0-9_]{1,64}$/.test(name) || /["\0]/.test(value)) wrong.push(part)
  }
  return wrong
}

function handleLaunchInput(target: HTMLInputElement | HTMLSelectElement, key: keyof LaunchOptions): void {
  if (!target.reportValidity()) return
  const field = launchFields.find(f => f.key === key)
  let value: string | boolean | number | null = target.value
  if (target instanceof HTMLInputElement) {
    if (target.type === 'checkbox') value = target.checked
    else if (target.type === 'number') value = target.value === '' ? null : target.valueAsNumber
  } else if (key === 'subrenderWorkers') {
    value = Number(target.value)
  }
  if (
    typeof value === 'number' &&
    (!Number.isFinite(value) || (field?.control === 'integer' && !Number.isSafeInteger(value)))
  ) {
    setNotice(t('Enter a valid number for {what}.', { what: field?.label ?? key }), true)
    return
  }
  setLaunchOptionValue(key, value)
}

function applyBestPreset(): void {
  const nvidia = isNvidiaGpu()
  if (nvidia) {
    // MFG-Unlocker only where it helps: RTX 20/30 (isRtx20or30); every other card keeps it off.
    config.launch.useMfgUnlocker = isRtx20or30()
    void saveConfig(config.launch.useMfgUnlocker ? t('MFG-Unlocker: On') : t('MFG-Unlocker: Off')).catch(() => undefined)
    pendingSettingWrites.upscaler = 'dlss'
    pendingSettingWrites.upscaler_mode = 'quality'
    pendingSettingWrites.frame_generation = '2x'
    pendingSettingWrites.frame_generator = 'dlss'
    pendingSettingWrites.reflex = 'on'
    values.upscaler = 'dlss'
    values.upscaler_mode = 'quality'
    values.frame_generation = '2x'
    values.frame_generator = 'dlss'
    values.reflex = 'on'
    void flushSettingWrites(t('DLSS Quality + DLSS FG 2× + Reflex'))
  } else {
    pendingSettingWrites.upscaler = 'fsr'
    pendingSettingWrites.upscaler_mode = 'quality'
    pendingSettingWrites.frame_generation = '2x'
    pendingSettingWrites.frame_generator = 'fsr'
    values.upscaler = 'fsr'
    values.upscaler_mode = 'quality'
    values.frame_generation = '2x'
    values.frame_generator = 'fsr'
    void flushSettingWrites(t('FSR Quality + FSR FG 2×'))
  }
  refreshSettingsViewPreservingFocus()
}

async function resetActiveSettingsTab(): Promise<void> {
  if (settingsTab === 'keybinds') {
    capturingBind = null
    savingCount++
    updateSyncPill()
    try {
      const payload = await invoke<BindingsPayload>('reset_bindings', {
        bindingsPath: config.paths.bindings,
        gameDir: config.paths.gameDir,
      })
      bindingsState = payload.bindings
      bindingsPath = payload.path
      bindingsExists = payload.exists
      bindingsError = undefined
      if (!config.paths.bindings && payload.path) {
        config.paths.bindings = payload.path
        await invoke<void>('save_config', { config })
      }
      drawSettingsTabContent()
      flashSaved(t('Keybinds reset'))
    } catch (error) {
      setNotice(error, true)
    } finally {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    }
    return
  }

  const resetKeys = (keys: string[]) => {
    let launchChanged = false
    for (const key of keys) {
      if (key === 'resolution') {
        config.launch.resolution = boot.defaultLaunch.resolution
        launchChanged = true
        continue
      }
      const def = definitions.get(key)
      if (def && !def.launchOnly) {
        delete values[key]
        pendingSettingWrites[key] = 'default'
      } else if (key in boot.defaultLaunch) {
        Object.assign(config.launch, { [key]: boot.defaultLaunch[key as keyof LaunchOptions] })
        launchChanged = true
      }
    }
    return launchChanged
  }

  let launchChanged = false
  let tabLabel = ''
  if (settingsTab === 'graphics') {
    tabLabel = t('Graphics')
    launchChanged = resetKeys([...graphicsTabFields, ...postfxFields])
  } else if (settingsTab === 'upscaling') {
    tabLabel = t('Upscaling & Frame Gen')
    launchChanged = resetKeys(upscalingTabFields)
  } else if (settingsTab === 'advanced') {
    tabLabel = t('Advanced')
    const allAdv = [
      ...advancedEngineFields,
      ...advancedOverrideFields,
      ...[...definitions.values()].filter(d => d.advanced).map(d => d.key),
    ]
    launchChanged = resetKeys(allAdv)
  }

  drawSettingsTabContent()
  if (launchChanged) await saveConfig(t('{tab} reset', { tab: tabLabel }))
  await flushSettingWrites(t('{tab} reset', { tab: tabLabel }))
}

/* ============================================================================
 * PC Setup
 * ============================================================================ */

let setupChecks: SetupCheck[] = []
let setupLoading = false
let setupBusy: string | null = null
let setupResults: Record<string, string> = {}
/** When the last check came back (ms), for the check log. */
let setupCheckedAt: number | null = null
let saveSources: SaveSource[] | null = null
let savesExtra: string | null = null

/** Mirrors `pcsetup::recommended_preset` (Rust): console and texture detail by VRAM. */
function recommendedPreset(): { console: string; texture: string } | null {
  const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
  if (gb <= 0) return null
  if (gb < 7) return { console: 'series-s', texture: '2 levels down' }
  if (gb < 11) return { console: 'series-s', texture: 'default' }
  return null
}

async function refreshSetup(): Promise<void> {
  if (setupLoading) return
  setupLoading = true
  if (tab === 'Setup') renderPane()
  try {
    const [checks, saves] = await Promise.all([
      invoke<SetupCheck[]>('pc_checks', {
        config,
        console: config.launch.console,
        texture: settingValue('texture_detail'),
      }),
      config.paths.dataDir
        ? invoke<SaveSource[]>('find_saves', { dataDir: config.paths.dataDir, extra: savesExtra })
        : Promise.resolve([] as SaveSource[]),
    ])
    setupChecks = checks
    setupCheckedAt = Date.now()
    saveSources = saves
  } catch (error) {
    setNotice(error, true)
  } finally {
    setupLoading = false
    if (tab === 'Setup') renderPane()
    updateSetupBadge()
  }
}

function updateSetupBadge(): void {
  const badge = el('nav-badge-setup')
  if (!badge) return
  const problems = setupProblems().length
  badge.hidden = problems === 0
  badge.textContent = String(problems)
  updateIssueLine()
  updatePlayHero()
}

async function applySetupFix(id: string): Promise<boolean> {
  setupBusy = id
  if (tab === 'Setup') renderPane()
  try {
    if (id === 'preset') {
      const preset = recommendedPreset()
      if (preset) {
        if (config.launch.console !== preset.console) {
          config.launch.console = preset.console
          await saveConfig(t('Console: Series S'))
        }
        if (preset.texture !== 'default' && settingValue('texture_detail') !== preset.texture) {
          saveTitleSetting('texture_detail', preset.texture, t('Texture Detail'))
          await flushSettingWrites(t('Recommended settings'))
        }
      }
      setupResults[id] = t('Recommended settings applied.')
    } else if (id === 'gpu') {
      await invoke<void>('open_link', { name: 'mandy-releases' })
    } else if (id === 'driver') {
      await invoke<void>('open_link', { name: 'nvidia-driver' })
    } else {
      setupResults[id] = await invoke<string>('pc_fix', { config, id })
    }
    return true
  } catch (error) {
    setupResults[id] = String(error)
    return false
  } finally {
    setupBusy = null
  }
}

async function applyAllSetupFixes(): Promise<void> {
  // Links (AMD notice, driver page) are not fixes: leave them to their buttons.
  const fixable = setupChecks.filter(c => c.fix && c.id !== 'gpu' && c.id !== 'driver')
  for (const check of fixable) await applySetupFix(check.id)
  await refreshSetup()
  const reboot = fixable.some(c => c.reboot)
  setNotice(
    reboot
      ? t('Recommended fixes applied. Restart Windows so the pagefile / GPU scheduling changes take effect.')
      : t('Recommended fixes applied.'),
  )
}

/** A Mesuré / Attendu value in the interface's language. */
function factText(fact: SetupFact | null | undefined): string {
  return fact ? t(fact.text, fact.vars) : ''
}

function setupStateLabel(check: SetupCheck): string {
  return check.status === 'ok'
    ? t('In order')
    : check.status === 'bad'
      ? t('Fix needed')
      : check.status === 'warn'
        ? t('Recommended')
        : t('Info')
}

function renderSetupRow(check: SetupCheck): string {
  const tone = check.status === 'ok' ? 'ok' : check.status === 'info' ? 'info' : 'warn'
  const busy = setupBusy === check.id
  const result = setupResults[check.id]
  const flags = [check.admin ? t('asks for admin') : '', check.reboot ? t('needs a restart') : ''].filter(Boolean).join(' · ')
  const measured = factText(check.measured)
  const expected = factText(check.expected)
  const showDetail = check.status !== 'ok' || !measured
  return `
    <div class="tr" role="row" data-status="${esc(check.status)}">
      <span class="tr-icon ${tone}">${check.status === 'ok' ? icons.check : check.status === 'info' ? icons.info : icons.alert}</span>
      <div class="tr-title" title="${esc(t(check.detail))}">
        <b>${esc(t(check.title))}</b>
        ${showDetail ? `<small>${esc(t(check.detail))}</small>` : ''}
        ${result ? `<small class="tr-result">${esc(result)}</small>` : ''}
      </div>
      <span class="mono tr-measured">${esc(measured || '—')}</span>
      <span class="mono tr-expected">${esc(expected || '—')}</span>
      <span class="tr-state ${tone}">${esc(setupStateLabel(check))}</span>
      <span class="tr-act">${
        check.fix
          ? `<button type="button" class="btn sm ${check.status === 'bad' ? 'primary' : ''}" data-action="setup-fix" data-fix="${esc(check.id)}"${busy || setupBusy ? ' disabled' : ''} title="${esc(flags)}">
              <span>${esc(busy ? t('Applying…') : t(check.fix))}</span>
            </button>
            ${flags ? `<small class="setup-flags">${esc(flags)}</small>` : ''}`
          : ''
      }</span>
    </div>`
}

/** The last check's log: when it came back, each check's id, its state and what it read. */
function renderSetupLog(): string {
  if (!setupChecks.length || setupCheckedAt == null) return ''
  const time = new Date(setupCheckedAt)
  const pad = (n: number) => String(n).padStart(2, '0')
  const stamp = `${pad(time.getHours())}:${pad(time.getMinutes())}:${pad(time.getSeconds())}`
  const width = Math.max(...setupChecks.map(c => c.id.length))
  const lines = setupChecks
    .map(check => {
      const word = check.status === 'ok' ? t('ok') : check.status === 'info' ? t('info') : t('to do')
      const cls = check.status === 'ok' ? 'o' : check.status === 'info' ? '' : 'w'
      const what = factText(check.measured) || t(check.detail)
      return `<div><span class="t">${stamp}</span>  ${esc(check.id.padEnd(width))}  <span class="${cls}">${esc(word.padEnd(8))}</span>${esc(what)}</div>`
    })
    .join('')
  return `
    <section class="log" aria-label="${esc(t('Check log'))}">
      <h2>${esc(t('Check log'))}<span class="mono">${esc(formatAgo(setupCheckedAt / 1000))}</span></h2>
      ${lines}
    </section>`
}

function renderSaves(): string {
  if (!config.paths.dataDir) return ''
  const list = saveSources ?? []
  const rows = list.length
    ? list
        .map(src => {
          const when = src.newest ? new Date(src.newest * 1000).toLocaleString() : t('unknown date')
          return `
            <article class="runtime-row">
              <div class="runtime-info">
                <div class="runtime-title-line">
                  <span class="dot ok"></span>
                  <h2 class="runtime-title">${esc(src.label)}</h2>
                  <span class="runtime-tag">${esc(src.slots === 1 ? t('1 save') : t('{n} saves', { n: src.slots }))}</span>
                </div>
                <p class="runtime-detail">${esc(t('{folder} · newest {when}', { folder: src.dataDir, when }))}</p>
                ${setupResults['saves:' + src.dataDir] ? `<p class="runtime-files-note">${esc(setupResults['saves:' + src.dataDir])}</p>` : ''}
              </div>
              <div class="runtime-actions">
                <button type="button" class="btn sm primary" data-action="saves-import" data-source="${esc(src.dataDir)}"${setupBusy ? ' disabled' : ''}>
                  ${icons.download}<span>${esc(t('Import saves'))}</span>
                </button>
              </div>
            </article>`
        })
        .join('')
    : `<div class="empty-state">${esc(
        saveSources === null
          ? t('Looking for Mandy saves…')
          : t('No Mandy saves found automatically. Pick the Mandy folder (the one with leonida.exe or its data folder).'),
      )}</div>`
  return `
    <section class="runtimes-header-bar">
      <div class="runtimes-summary">
        <div class="runtimes-summary-top">
          <span class="card-title">${esc(t('Coming from Mandy?'))}</span>
        </div>
        <div class="runtimes-dir"><span class="runtimes-dir-text">${esc(t('Bring your story saves over. Your current Mandy saves are backed up first, never deleted.'))}</span></div>
      </div>
      <div class="runtimes-top-actions">
        <button type="button" class="btn sm" data-action="saves-browse">${icons.folder}<span>${esc(t('Pick folder'))}</span></button>
      </div>
    </section>
    <section class="card" aria-label="${esc(t('Mandy saves'))}">${rows}</section>`
}

/** Diagnostic mode is on: asked for the start being made, or the running game was started with it. */
function diagnosticOn(): boolean {
  return diagnosticArmed || !!(process?.active && process.diagnostic)
}

function fileProblemText(kind: string, found: number | null, expected: number): string {
  if (kind === 'missing') return t('missing')
  if (kind === 'size') return t('{found} bytes, {expected} expected', { found: found ?? 0, expected })
  if (kind === 'changed') return t('different content')
  return t('unreadable')
}

function fileCheckSummary(result: GameFilesCheck): string {
  if (result.state === 'ok') return t('All {n} files match the package.', { n: result.total })
  if (result.state === 'bad') return t('{n} of {total} files differ from the package.', { n: result.problems.length, total: result.total })
  if (result.state === 'cancelled') return t('The check was cancelled.')
  return t('Choose the game folder in Settings → Game & Paths first.')
}

function updateFileCheckProgress(): void {
  const progress = fileCheckProgress
  const label = el('gamefiles-label')
  const pct = el('gamefiles-pct')
  const fill = el('gamefiles-fill')
  if (!progress || !label || !pct || !fill) return
  const share = progress.totalBytes > 0 ? Math.min(100, (progress.doneBytes / progress.totalBytes) * 100) : 0
  label.textContent = t('{done} / {total} files · {read} of {size} · {file}', {
    done: progress.doneFiles,
    total: progress.totalFiles,
    read: formatBytes(progress.doneBytes),
    size: formatBytes(progress.totalBytes),
    file: progress.file,
  })
  pct.textContent = `${Math.floor(share)}%`
  fill.style.width = `${share}%`
}

/** Prepare the PC's full check of the game's files (SHA-256 of every file against the package's manifest). */
function renderGameFiles(): string {
  const result = fileCheckResult
  const problems = result?.problems ?? []
  const list = problems.length
    ? `<div class="gamefiles-list">${problems
        .map(p => `<div><span class="mono">${esc(p.name)}</span><span>${esc(fileProblemText(p.kind, p.found, p.expected))}</span></div>`)
        .join('')}</div>`
    : ''
  const resultLine = fileCheckError
    ? `<p class="runtime-files-note gamefiles-bad">${esc(fileCheckError)}</p>`
    : result
      ? `<p class="runtime-files-note${result.state === 'bad' ? ' gamefiles-bad' : ''}"><span class="dot ${result.state === 'ok' ? 'ok' : result.state === 'bad' ? 'danger' : 'warn'}"></span>${esc(fileCheckSummary(result))}${
          result.state === 'ok' || result.state === 'bad'
            ? ` <span class="muted">${esc(t('{size} read in {time}', { size: formatBytes(result.bytes), time: formatSecs(Math.round(result.seconds)) }))}</span>`
            : ''
        }</p>${result.state === 'bad' ? `<p class="runtime-files-note">${esc(t('Copy the whole game again from your own Xbox, then check again.'))}</p>` : ''}`
      : ''
  return `
    <section class="runtimes-header-bar">
      <div class="runtimes-summary">
        <div class="runtimes-summary-top">
          <span class="card-title">${esc(t('Game files'))}</span>
        </div>
        <div class="runtimes-dir"><span class="runtimes-dir-text">${esc(
          t('PLAY checks every file is there with its size. The full check reads each file (about 210 GB) and compares its SHA-256 with the package: several minutes to an hour.'),
        )}</span></div>
      </div>
      <div class="runtimes-top-actions">
        ${
          fileCheckRunning
            ? `<button type="button" class="btn sm" data-action="gamefiles-cancel">${icons.close}<span>${esc(t('Cancel'))}</span></button>`
            : `<button type="button" class="btn sm" data-action="gamefiles-check"${!config.paths.gameDir || process?.active ? ' disabled' : ''}>${icons.shieldCheck}<span>${esc(t('Check the game files'))}</span></button>`
        }
      </div>
    </section>
    ${
      fileCheckRunning || result || fileCheckError
        ? `<section class="card gamefiles-card" aria-label="${esc(t('Game files'))}">
            ${
              fileCheckRunning
                ? `<div class="runtime-progress-slot">
                    <div class="runtime-progress-meta"><span id="gamefiles-label">${esc(t('Starting…'))}</span><span id="gamefiles-pct"></span></div>
                    <div class="progress-track"><div class="progress-fill" id="gamefiles-fill"></div></div>
                  </div>`
                : ''
            }
            ${resultLine}
            ${list}
          </section>`
        : ''
    }`
}

/** Mandy's help tools: Copy my info, Save logs for a bug report, Run in diagnostic mode. */
function renderHelpTools(): string {
  const playBlocked = isBusyProcess() || runtimeBusy || updateInstalling || !ready || fileCheckRunning || recommendBusy
  return `
    <section class="runtimes-header-bar">
      <div class="runtimes-summary">
        <div class="runtimes-summary-top">
          <span class="card-title">${esc(t('Asking for help'))}</span>
          ${diagnosticOn() ? `<span class="readiness-pill diag-pill"><span class="dot danger"></span><span>${esc(t('Diagnostic mode'))}</span></span>` : ''}
        </div>
        <div class="runtimes-dir"><span class="runtimes-dir-text">${esc(
          t('Copy my info gives what helpers ask first (PC, driver, options, game files) without your folder names. The logs zip is for a bug report. Diagnostic mode starts the game once with the whole crash tracing (slower), then opens the logs folder.'),
        )}</span></div>
        ${diagResult ? `<p class="runtime-files-note${diagResult.error ? ' gamefiles-bad' : ''}">${esc(diagResult.text)}</p>` : ''}
      </div>
      <div class="runtimes-top-actions">
        <button type="button" class="btn sm" data-action="diag-copy-info"${diagBusy ? ' disabled' : ''}>${icons.copy}<span>${esc(diagBusy === 'info' ? t('Copying…') : t('Copy my info'))}</span></button>
        <button type="button" class="btn sm" data-action="diag-save-logs"${diagBusy || !config.paths.leonidaExe ? ' disabled' : ''}>${icons.download}<span>${esc(diagBusy === 'logs' ? t('Saving…') : t('Save logs for a bug report'))}</span></button>
        <button type="button" class="btn sm" data-action="diag-play"${playBlocked ? ' disabled' : ''} title="${esc(t('Starts the game now, with the whole crash tracing, for this start only.'))}">${icons.play}<span>${esc(t('Run in diagnostic mode'))}</span></button>
      </div>
    </section>`
}

async function runFullFileCheck(): Promise<void> {
  if (fileCheckRunning) return
  fileCheckRunning = true
  fileCheckProgress = null
  fileCheckResult = null
  fileCheckError = null
  if (tab === 'Setup') renderPane()
  try {
    fileCheckResult = await invoke<GameFilesCheck>('check_game_files', { config })
  } catch (error) {
    fileCheckError = String(error)
  } finally {
    fileCheckRunning = false
    fileCheckProgress = null
    if (tab === 'Setup') renderPane()
    updateChrome()
  }
}

function renderSetup(): string {
  const list = setupChecks.length
    ? setupChecks.map(renderSetupRow).join('')
    : `<div class="empty-state">${esc(setupLoading ? t('Checking your PC…') : t('Press Recheck to check your PC.'))}</div>`
  return `
    <div class="setup-stack">
      <section class="table" role="table" aria-label="${esc(t('PC checks'))}">
        <div class="tr th" role="row"><span></span><span>${esc(t('Check'))}</span><span>${esc(t('Measured'))}</span><span>${esc(t('Expected'))}</span><span>${esc(t('State'))}</span><span></span></div>
        ${list}
      </section>
      ${renderSetupLog()}
      ${renderGameFiles()}
      ${renderHelpTools()}
      ${renderSaves()}
    </div>`
}

function selectTab(next: Tab, focus = false): void {
  if (tab !== next) {
    tab = next
    if (notice && !notice.error) setNotice()
    renderPane()
    const canvas = el('canvas')
    if (canvas) canvas.scrollTop = 0
    if (tab === 'Settings' || tab === 'Play') void refreshSettings()
    if (tab === 'Runtimes' && !runtimeBusy) void refreshRuntimes()
    if (tab === 'Setup') void refreshSetup()
  }
  if (focus) el('tab-' + next)?.focus()
}

/* ============================================================================
 * Named Actions
 * ============================================================================ */

async function runAction(name: string, triggerBtn?: HTMLButtonElement): Promise<void> {
  switch (name) {
    case 'dismiss-notice':
      setNotice()
      break
    case 'hero-play':
    case 'topbar-launch':
      if (process?.active) await stopProcess()
      else await launchProcess('play')
      break
    case 'stop-process':
      await stopProcess()
      break
    case 'rail-status':
      if (process?.active || process?.failed) selectTab('Console')
      else selectTab('Play')
      break
    case 'open-palette':
      setPaletteOpen(!paletteOpen)
      break
    case 'close-palette':
      setPaletteOpen(false)
      break
    case 'win-min':
      await getCurrentWindow().minimize()
      break
    case 'win-max':
      await getCurrentWindow().toggleMaximize()
      await syncWindowMaxState()
      break
    case 'win-close':
      await getCurrentWindow().close()
      break
    case 'palette-reset': {
      const activePreset = detectActivePreset(config.theme)
      const custom = hasCustomTokenOverrides(config.theme)
      config.theme = custom ? buildThemeForPreset(activePreset) : buildThemeForPreset('mandy')
      applyThemeToDocument(config.theme)
      drawPaletteDrawer()
      updatePaletteTrigger()
      await saveConfig()
      break
    }
    case 'palette-copy': {
      const css = formatCssTokensSnippet(config.theme)
      await navigator.clipboard.writeText(css)
      if (triggerBtn) {
        const prev = triggerBtn.innerHTML
        triggerBtn.innerHTML = `${icons.check}<span>${esc(t('Copied'))}</span>`
        window.clearTimeout(copyFeedbackTimer)
        copyFeedbackTimer = window.setTimeout(() => {
          triggerBtn.innerHTML = prev
        }, 1600)
      }
      break
    }
    case 'clear-search': {
      search = ''
      const inp = el<HTMLInputElement>('setting-search')
      if (inp) {
        inp.value = ''
        inp.focus()
      }
      drawSettingsTabContent()
      break
    }
    case 'recommend-apply':
      void answerRecommend('apply')
      break
    case 'recommend-decline':
      void answerRecommend('decline')
      break
    case 'apply-best-preset':
      applyBestPreset()
      break
    case 'install-dlss-fg': {
      const stack = dlssFgStackState()
      const toInstall = stack.missingIds.length ? stack.missingIds : ['streamline', 'mfg']
      await installRuntimeIds(toInstall)
      if (isNvidiaGpu()) {
        applyBestPreset()
      }
      break
    }
    case 'reload-settings':
      await refreshSettings(true)
      break
    case 'reload-bindings':
      capturingBind = null
      await refreshBindings(true)
      break
    case 'reset-tab':
      await resetActiveSettingsTab()
      break
    case 'refresh-runtimes':
      await refreshRuntimes()
      break
    case 'copy-runtime-dir': {
      const dir = leonidaRootDir()
      if (!dir) break
      await navigator.clipboard.writeText(dir)
      setNotice(t('Copied runtime directory path.'))
      break
    }
    case 'toggle-autoscroll': {
      autoScroll = !autoScroll
      if (triggerBtn) triggerBtn.setAttribute('aria-pressed', String(autoScroll))
      if (autoScroll) {
        const output = el('log-console')
        if (output) output.scrollTop = output.scrollHeight
        const jump = el('jump-latest')
        if (jump) jump.hidden = true
      }
      break
    }
    case 'jump-latest': {
      autoScroll = true
      const toggleBtn = el('toggle-autoscroll')
      if (toggleBtn) toggleBtn.setAttribute('aria-pressed', 'true')
      const output = el('log-console')
      if (output) output.scrollTop = output.scrollHeight
      const jump = el('jump-latest')
      if (jump) jump.hidden = true
      break
    }
    case 'copy-logs': {
      const visible = filteredLogs()
      if (!visible.length) break
      await navigator.clipboard.writeText(visible.map(formatPlainLog).join(''))
      if (triggerBtn) {
        const prev = triggerBtn.innerHTML
        triggerBtn.innerHTML = `${icons.check}<span>${esc(t('Copied'))}</span>`
        window.setTimeout(() => {
          triggerBtn.innerHTML = prev
        }, 1400)
      }
      break
    }
    case 'reload-language':
      // The texts are read when the page loads: reload it once the config is written. Not while a game or the
      // shader preparation runs: the window would lose its log and the process's state.
      if (process?.active) break
      await saveConfig().catch(() => undefined)
      window.location.reload()
      break
    case 'clear-logs':
      logLines = []
      updateConsoleFilterCounts()
      appendConsoleLines([], true)
      setNotice()
      break
    case 'clear-cache':
      // Two clicks, as no dialog is allowed: the first arms it for 5 s.
      if (!clearCacheArmed) {
        clearCacheArmed = true
        refreshSettingsViewPreservingFocus()
        window.setTimeout(() => {
          clearCacheArmed = false
          refreshSettingsViewPreservingFocus()
        }, 5000)
        break
      }
      clearCacheArmed = false
      try {
        const freed = await invoke<number>('clear_shader_cache', { config })
        setNotice(t('Shader cache cleared ({size}).', { size: `${(freed / 1024 ** 3).toFixed(1)} Go` }))
      } catch (error) {
        setNotice(error, true)
      }
      refreshSettingsViewPreservingFocus()
      break
    case 'open-logs':
      await invoke<void>('open_logs')
      break
    case 'open-link':
      await invoke<void>('open_link', { name: triggerBtn?.dataset.link ?? '' })
      break
    case 'setup-recheck':
      setupResults = {}
      await refreshSetup()
      break
    case 'setup-fix': {
      const id = triggerBtn?.dataset.fix ?? ''
      if (id) {
        await applySetupFix(id)
        await refreshSetup()
      }
      break
    }
    case 'setup-apply-all':
      await applyAllSetupFixes()
      break
    case 'gamefiles-check':
      await runFullFileCheck()
      break
    case 'gamefiles-cancel':
      await invoke<void>('cancel_game_files_check')
      break
    case 'diag-copy-info':
      diagBusy = 'info'
      renderPane()
      try {
        const text = await invoke<string>('copy_info', { config, diagnostic: diagnosticOn() })
        await navigator.clipboard.writeText(text)
        diagResult = { text: t('Your info is on the clipboard: paste it in your help request.'), error: false }
      } catch (error) {
        diagResult = { text: String(error), error: true }
      } finally {
        diagBusy = null
        renderPane()
      }
      break
    case 'diag-save-logs':
      diagBusy = 'logs'
      renderPane()
      try {
        await flushSettingWrites()
        const saved = await invoke<SavedLogs>('save_logs', { config, diagnostic: diagnosticOn() })
        diagResult = {
          text: saved.warning
            ? t('leonida.exe made no zip ({why}): this one holds the launcher log only. Check it before sharing: {file}', { why: saved.warning, file: baseName(saved.path) })
            : t('Logs saved, Explorer shows the zip. Check it before sharing: {file}', { file: baseName(saved.path) }),
          error: !!saved.warning,
        }
      } catch (error) {
        diagResult = { text: String(error), error: true }
      } finally {
        diagBusy = null
        renderPane()
      }
      break
    case 'diag-play':
      await launchProcess('play', true)
      break
    case 'saves-browse': {
      const chosen = await open({ title: t('Select your Mandy folder'), directory: true, multiple: false })
      if (typeof chosen === 'string') {
        savesExtra = chosen
        await refreshSetup()
        if (!(saveSources ?? []).length) setNotice(t('No saves found in that folder (looked for data\\7952987A\\saves).'), true)
      }
      break
    }
    case 'saves-import': {
      const source = triggerBtn?.dataset.source ?? ''
      if (source && config.paths.dataDir) {
        setupBusy = 'saves'
        renderPane()
        try {
          setupResults['saves:' + source] = await invoke<string>('import_saves', { source, dataDir: config.paths.dataDir })
        } catch (error) {
          setupResults['saves:' + source] = String(error)
        } finally {
          setupBusy = null
          renderPane()
        }
      }
      break
    }
    case 'check-update':
      await checkForUpdates(true)
      break
    case 'install-update':
      await installUpdate()
      break
    case 'dismiss-update':
      updateDismissed = true
      drawUpdateUi()
      break
  }
}

/* ============================================================================
 * Auto-Updater (Mandy's Forgejo releases only)
 * ============================================================================ */

function drawUpdateUi(): void {
  const version = boot?.appVersion || ''
  // "1.9.0-beta.2" reads "1.9.0 beta.2" under the name.
  const shown = version.replace('-', ' ')
  const railBtn = el<HTMLButtonElement>('rail-update-btn')
  if (railBtn) {
    railBtn.disabled = updateChecking || updateInstalling
    railBtn.classList.toggle('has-update', Boolean(updateInfo?.updateAvailable))
    if (updateInstalling) {
      railBtn.innerHTML = `<span class="rail-update-label">${esc(t('Updating…'))}</span>`
    } else if (updateChecking) {
      railBtn.innerHTML = `<span class="rail-update-ver">${esc(shown)}</span><span class="rail-update-label">${esc(t('Checking…'))}</span>`
    } else if (updateInfo?.updateAvailable) {
      railBtn.innerHTML = `<span class="rail-update-label">${esc(t('Update v{version}', { version: updateInfo.latestVersion }))}</span>`
      railBtn.title = t('Mandy v{version} is available — click to install', { version: updateInfo.latestVersion })
    } else {
      railBtn.innerHTML = `<span class="rail-update-ver">${esc(shown)}</span>`
      railBtn.title = t('Mandy v{version} — check for updates (Forgejo)', { version })
    }
  }

  const banner = el('update-banner')
  if (!banner) return
  const show = updateInstalling || (Boolean(updateInfo?.updateAvailable) && !updateDismissed)
  banner.hidden = !show
  if (!show) return

  if (updateInstalling) {
    const p = updateProgress
    const msg = p?.message || t('Preparing update…')
    const hasTotal = p?.total != null && p.total > 0
    const pct = hasTotal ? Math.min(100, Math.round((p!.bytes / p!.total!) * 100)) : null
    const detail =
      p?.stage === 'downloading' && hasTotal
        ? `${formatBytes(p.bytes)} / ${formatBytes(p.total!)} (${pct}%)`
        : p?.stage === 'downloading' && p.bytes > 0
          ? formatBytes(p.bytes)
          : ''
    banner.innerHTML = `
      <div class="update-banner-head">
        <div class="update-banner-copy">
          <strong>${esc(msg)}</strong>
          ${detail ? `<small>${esc(detail)}</small>` : ''}
        </div>
      </div>
      <div class="update-banner-track${pct == null ? ' indeterminate' : ''}">
        <div class="update-banner-fill" style="width:${pct ?? 35}%"></div>
      </div>`
    return
  }

  if (updateInfo?.updateAvailable) {
    const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
    const busy = isBusyProcess() || runtimeBusy
    banner.innerHTML = `
      <div class="update-banner-head">
        <div class="update-banner-copy">
          <strong>${esc(t('Mandy v{version} is available', { version: updateInfo.latestVersion }))}</strong>
          <small>${esc(t('Installed v{version}', { version: updateInfo.currentVersion }))}${esc(sizeText)} · ${esc(t('Verified with SHA-256 from {source}', { source: updateInfo.source ?? 'Forgejo' }))}</small>
        </div>
        <div class="update-banner-actions">
          <button type="button" class="btn sm ghost" data-action="dismiss-update">${esc(t('Later'))}</button>
          <button type="button" class="btn sm primary" data-action="install-update"${busy ? ' disabled' : ''}>
            <span>${esc(t('Update & Restart'))}</span>
          </button>
        </div>
      </div>`
  }
}

async function checkForUpdates(manual: boolean): Promise<void> {
  if (updateChecking || updateInstalling) return
  if (manual && updateInfo?.updateAvailable && updateDismissed) {
    updateDismissed = false
    drawUpdateUi()
    return
  }
  updateChecking = true
  drawUpdateUi()
  try {
    const info = await invoke<UpdateInfo>('check_update')
    updateInfo = info
    if (info.updateAvailable) {
      updateDismissed = false
    } else if (manual) {
      setNotice(t('Mandy v{version} is up to date.', { version: info.currentVersion }))
    }
  } catch (error) {
    if (manual) setNotice(error, true)
  } finally {
    updateChecking = false
    drawUpdateUi()
  }
}

async function installUpdate(): Promise<void> {
  if (updateInstalling) return
  if (isBusyProcess()) {
    setNotice(t('Stop Mandy before installing an update.'), true)
    return
  }
  if (runtimeBusy) {
    setNotice(t('Wait for runtime installation to finish before updating.'), true)
    return
  }
  updateInstalling = true
  updateDismissed = false
  updateProgress = { stage: 'checking', message: t('Starting update…'), bytes: 0, total: null }
  updateChrome()
  try {
    await invoke<UpdateInfo>('install_update', { leonidaExe: config.paths.leonidaExe })
  } catch (error) {
    updateInstalling = false
    updateProgress = undefined
    setNotice(error, true)
    updateChrome()
  }
}

/* ============================================================================
 * Event Delegation & Keyboard Navigation
 * ============================================================================ */

function wireEvents(): void {
  app.addEventListener('click', async event => {
    const target = event.target as HTMLElement

    if (target.id === 'drawer-backdrop') {
      setPaletteOpen(false)
      return
    }

    const button = target.closest<HTMLButtonElement>('button')
    if (!button) return

    try {
      if (button.dataset.uiScale) {
        writeUiScale(button.dataset.uiScale)
        for (const b of document.querySelectorAll<HTMLButtonElement>('[data-ui-scale]')) {
          b.setAttribute('aria-pressed', String(b.dataset.uiScale === button.dataset.uiScale))
        }
        await applyUiScale()
        return
      } else if (button.dataset.kbCancel) {
        capturingBind = null
        drawSettingsTabContent()
        return
      } else if (button.dataset.kbBindEsc) {
        commitCapturedKey('Esc')
        return
      } else if (button.dataset.kbCapture) {
        const action = button.dataset.kbCapture
        const index = button.dataset.kbIndex !== undefined ? Number.parseInt(button.dataset.kbIndex, 10) : null
        capturingBind = { action, index: Number.isNaN(index as number) ? null : index }
        drawSettingsTabContent()
        return
      } else if (button.dataset.kbRemove && button.dataset.kbIndex !== undefined && bindingsState) {
        const action = button.dataset.kbRemove
        const idx = Number.parseInt(button.dataset.kbIndex, 10)
        const list = [...(bindingsState.keys[action] ?? [])]
        if (idx >= 0 && idx < list.length) {
          list.splice(idx, 1)
          bindingsState.keys[action] = list
          drawSettingsTabContent()
          void persistBindings(t('Keybind removed'))
        }
        return
      } else if (button.dataset.kbSprint && bindingsState) {
        bindingsState.sprintMode = button.dataset.kbSprint as SprintMode
        drawSettingsTabContent()
        void persistBindings(t('Sprint mode saved'))
        return
      } else if (button.dataset.kbPrompts && bindingsState) {
        bindingsState.prompts = button.dataset.kbPrompts as PromptStyle
        drawSettingsTabContent()
        void persistBindings(t('Button prompts saved'))
        return
      } else if (button.dataset.kbAutocenter && bindingsState) {
        bindingsState.vehicleAutoCenter = button.dataset.kbAutocenter as AutoCenterMode
        drawSettingsTabContent()
        void persistBindings(t('Vehicle auto-center saved'))
        return
      } else if (button.dataset.jumpSettings) {
        capturingBind = null
        settingsTab = button.dataset.jumpSettings as SettingsTab
        selectTab('Settings')
      } else if (button.dataset.tab) {
        capturingBind = null
        selectTab(button.dataset.tab as Tab)
      } else if (button.dataset.settingsTab) {
        capturingBind = null
        settingsTab = button.dataset.settingsTab as SettingsTab
        drawSettingsTabContent()
        const canvas = el('canvas')
        if (canvas) canvas.scrollTop = 0
      } else if (button.dataset.action) {
        await runAction(button.dataset.action, button)
      } else if (button.dataset.pick) {
        await pickPath(button.dataset.pick as keyof Paths | 'mfgUnlocker')
      } else if (button.dataset.clearPath) {
        await changePath(button.dataset.clearPath as keyof Paths | 'mfgUnlocker', '')
      } else if (button.dataset.process) {
        await launchProcess(button.dataset.process as ProcessKind)
      } else if (button.dataset.runtime) {
        await runRuntimeAction(button.dataset.runtime, button.dataset.package)
      } else if (button.dataset.openRuntimeFolder !== undefined) {
        await openRuntimeFolderDialog(button.dataset.openRuntimeFolder)
      } else if (button.dataset.segKind && button.dataset.segKey && button.dataset.segValue !== undefined) {
        const kind = button.dataset.segKind
        const key = button.dataset.segKey
        const val = button.dataset.segValue
        if (kind === 'setting') {
          saveTitleSetting(key, val)
          refreshSettingsViewPreservingFocus()
        } else {
          setLaunchOptionValue(key as keyof LaunchOptions, val)
        }
      } else if (button.dataset.revertKind && button.dataset.revertKey) {
        const kind = button.dataset.revertKind
        const key = button.dataset.revertKey
        if (kind === 'setting') {
          saveTitleSetting(key, 'default')
          refreshSettingsViewPreservingFocus()
        } else if (key === 'mfgUnlocker') {
          await changePath('mfgUnlocker', '')
        } else {
          const defVal = boot.defaultLaunch[key as keyof LaunchOptions]
          setLaunchOptionValue(key as keyof LaunchOptions, defVal)
        }
      } else if (button.dataset.logFilter) {
        logFilter = button.dataset.logFilter as LogFilter
        for (const b of document.querySelectorAll<HTMLButtonElement>('[data-log-filter]')) {
          b.setAttribute('aria-pressed', String(b.dataset.logFilter === logFilter))
        }
        appendConsoleLines(logLines, true)
      } else if (button.dataset.preset) {
        const nextPreset = button.dataset.preset as PresetId
        config.theme = buildThemeForPreset(nextPreset)
        applyThemeToDocument(config.theme)
        drawPaletteDrawer()
        updatePaletteTrigger()
        await saveConfig()
      }
    } catch (error) {
      setNotice(error, true)
    }
  })

  app.addEventListener('change', event => {
    const target = event.target as HTMLInputElement | HTMLSelectElement
    if (target.dataset.path) {
      void changePath(target.dataset.path as keyof Paths | 'mfgUnlocker', target.value.trim())
    } else if (target.dataset.language) {
      setLanguage(target.value)
    } else if (target.dataset.setting) {
      saveTitleSetting(target.dataset.setting, target.value)
      refreshSettingsViewPreservingFocus()
    } else if (target.dataset.option) {
      handleLaunchInput(target, target.dataset.option as keyof LaunchOptions)
    } else if (target.dataset.kbBool && bindingsState) {
      const key = target.dataset.kbBool as
        | 'nativeAim'
        | 'invertY'
        | 'menuMouse'
        | 'keyboardDriving'
        | 'nativeActions'
        | 'wheelWeaponSwitch'
      bindingsState[key] = (target as HTMLInputElement).checked
      void persistBindings(t('Saved'))
    } else if (target.dataset.kbNum && bindingsState) {
      const key = target.dataset.kbNum as 'aimSensitivity' | 'sensitivity'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] =
          key === 'aimSensitivity'
            ? Math.min(0.05, Math.max(0.00005, parsed))
            : Math.min(5, Math.max(0.005, parsed))
        drawSettingsTabContent()
        void persistBindings(t('Sensitivity saved'))
      } else {
        target.value = String(bindingsState[key])
      }
    } else if (target.dataset.swatchHex) {
      const token = target.dataset.swatchHex
      if (!isValidHex(target.value)) {
        const resolved = resolveEffectiveTokens(config.theme)
        target.value = resolved[token]
        target.removeAttribute('aria-invalid')
      }
    }
  })

  app.addEventListener('input', event => {
    const target = event.target as HTMLInputElement

    if (target.id === 'setting-search') {
      if (!search.trim()) untestedOpen = !!el<HTMLDetailsElement>('advanced-disclosure')?.open
      search = target.value
      const caret = target.selectionStart
      drawSettingsTabContent()
      const nextInp = el<HTMLInputElement>('setting-search')
      if (nextInp) {
        nextInp.focus()
        if (caret != null) nextInp.setSelectionRange(caret, caret)
      }
    } else if (target.dataset.slider) {
      const key = target.dataset.slider
      const idx = Number.parseInt(target.value, 10)
      if (key === 'upscaler_sharpening') {
        const steps = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1']
        saveTitleSetting(key, steps[idx] ?? 'default', undefined, 180)
        syncSliderInPlace(key)
      } else if (key === 'gamma') {
        saveTitleSetting(key, String(idx), undefined, 180)
        syncSliderInPlace(key)
      }
    } else if (target.dataset.kbRange && bindingsState) {
      const key = target.dataset.kbRange as 'aimSensitivity' | 'sensitivity'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] = parsed
        const min = Number.parseFloat(target.min)
        const max = Number.parseFloat(target.max)
        const pct = Math.max(0, Math.min(100, ((parsed - min) / (max - min)) * 100))
        target.style.setProperty('--fill', `${pct}%`)
        const numInput = document.querySelector<HTMLInputElement>(`input[data-kb-num="${key}"]`)
        if (numInput) numInput.value = String(parsed)
        scheduleBindingsSave(t('Sensitivity saved'))
      }
    } else if (target.dataset.swatchPicker) {
      const key = target.dataset.swatchPicker
      const isCore = CORE_TOKEN_KEYS.includes(key as (typeof CORE_TOKEN_KEYS)[number])
      applyTokenColorChange(key, target.value, isCore)
    } else if (target.dataset.kbBool && bindingsState) {
      const key = target.dataset.kbBool as
        | 'nativeAim'
        | 'invertY'
        | 'menuMouse'
        | 'keyboardDriving'
        | 'nativeActions'
        | 'wheelWeaponSwitch'
      bindingsState[key] = (target as HTMLInputElement).checked
      void persistBindings(t('Saved'))
    } else if (target.dataset.kbNum && bindingsState) {
      const key = target.dataset.kbNum as 'aimSensitivity' | 'sensitivity'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] =
          key === 'aimSensitivity'
            ? Math.min(0.05, Math.max(0.00005, parsed))
            : Math.min(5, Math.max(0.005, parsed))
        drawSettingsTabContent()
        void persistBindings(t('Sensitivity saved'))
      } else {
        target.value = String(bindingsState[key])
      }
    } else if (target.dataset.swatchHex) {
      const key = target.dataset.swatchHex
      if (isValidHex(target.value)) {
        const isCore = CORE_TOKEN_KEYS.includes(key as (typeof CORE_TOKEN_KEYS)[number])
        applyTokenColorChange(key, target.value, isCore)
      } else {
        target.setAttribute('aria-invalid', 'true')
      }
    }
  })

  app.addEventListener(
    'toggle',
    event => {
      const target = event.target as HTMLElement
      if (target.id === 'palette-tokens-disclosure') {
        tokensOpen = (target as HTMLDetailsElement).open
      } else if (target.id === 'advanced-disclosure') {
        untestedOpen = (target as HTMLDetailsElement).open
      } else if (target.id === 'kb-look-disclosure') {
        lookKeysOpen = (target as HTMLDetailsElement).open
      }
    },
    true,
  )

  document.addEventListener(
    'keydown',
    event => {
      if (capturingBind) {
        event.preventDefault()
        event.stopPropagation()
        if (event.key === 'Escape') {
          capturingBind = null
          drawSettingsTabContent()
          return
        }
        const token = domKeyToToken(event)
        if (token) commitCapturedKey(token)
        return
      }
      if (event.key === 'Escape' && paletteOpen) {
        event.preventDefault()
        setPaletteOpen(false)
        return
      }

    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault()
      settingsTab = 'advanced'
      if (tab !== 'Settings') selectTab('Settings')
      else drawSettingsTabContent()
      el<HTMLInputElement>('setting-search')?.focus()
      return
    }

    if (!(event.target instanceof HTMLElement) || !event.target.closest('.rail-nav[role="tablist"]')) return
    const tabIds = TABS.map(t => t.id)
    const index = tabIds.indexOf(tab)
    switch (event.key) {
      case 'ArrowUp':
      case 'ArrowLeft':
        selectTab(tabIds[(index + tabIds.length - 1) % tabIds.length], true)
        break
      case 'ArrowDown':
      case 'ArrowRight':
        selectTab(tabIds[(index + 1) % tabIds.length], true)
        break
      case 'Home':
        selectTab(tabIds[0], true)
        break
      case 'End':
        selectTab(tabIds[tabIds.length - 1], true)
        break
      default:
        return
    }
    event.preventDefault()
  }, true)

  document.addEventListener(
    'mousedown',
    event => {
      if (!capturingBind) return
      const target = event.target as HTMLElement | null
      if (target?.closest('[data-kb-cancel], [data-kb-bind-esc]')) return
      event.preventDefault()
      event.stopPropagation()
      const token = mouseButtonToToken(event.button)
      if (token) commitCapturedKey(token)
    },
    true,
  )

  document.addEventListener(
    'contextmenu',
    event => {
      if (capturingBind) {
        event.preventDefault()
      }
    },
    true,
  )

  document.addEventListener(
    'wheel',
    event => {
      if (!capturingBind || event.deltaY === 0) return
      event.preventDefault()
      event.stopPropagation()
      commitCapturedKey(event.deltaY < 0 ? 'WheelUp' : 'WheelDown')
    },
    { capture: true, passive: false },
  )

  window.addEventListener('focus', () => {
    void refreshSettings()
  })

  window.setInterval(() => {
    if (!document.hidden && (tab === 'Settings' || tab === 'Play')) {
      void refreshSettings()
    }
  }, 2500)

  window.setInterval(() => {
    if (!process?.active || !telemetry.startedAt) return
    updateTopbarLiveChip()
    updateHeroLiveReadout()
    updateShaderDrawer()
    const statusText = el('rail-status-text')
    if (statusText && process.kind === 'play') {
      statusText.textContent = t('Running · {elapsed}', { elapsed: formatDuration(Date.now() - telemetry.startedAt) })
    }
  }, 1000)
}

/* ============================================================================
 * Shell Bootstrap
 * ============================================================================ */

/* ============================================================================
 * UI Scale: the whole page zooms with the window (like a console launcher), so a
 * maximized window on a big screen gets bigger type and controls instead of empty
 * space. Design size 1040x700 = 100 %. A fixed scale can be picked in Appearance.
 * ============================================================================ */

const UI_SCALE_KEY = 'mandy.uiScale'
const UI_SCALE_CHOICES: [string, string][] = [
  ['auto', t('Auto')],
  ['0.9', '90%'],
  ['1', '100%'],
  ['1.15', '115%'],
  ['1.3', '130%'],
]
let appliedZoom = 0

function readUiScale(): string {
  try {
    const value = localStorage.getItem(UI_SCALE_KEY)
    return value && UI_SCALE_CHOICES.some(([v]) => v === value) ? value : 'auto'
  } catch {
    return 'auto'
  }
}

function writeUiScale(value: string): void {
  try {
    localStorage.setItem(UI_SCALE_KEY, value)
  } catch {
    // storage unavailable: the choice lasts for this session only
  }
}

async function autoUiZoom(): Promise<number> {
  try {
    const win = getCurrentWindow()
    const [size, factor] = await Promise.all([win.innerSize(), win.scaleFactor()])
    const fit = Math.min(size.width / factor / 1040, size.height / factor / 700)
    return Math.min(1.5, Math.max(0.85, Math.round(fit * 20) / 20))
  } catch {
    return 1
  }
}

/** The smallest a page is drawn to fit the window; below it the page scrolls rather than become unreadable. */
const CANVAS_FIT_MIN = 0.6
let canvasFitQueued = false

/** Fits the open page in the window, once per frame at most. */
function scheduleCanvasFit(): void {
  if (canvasFitQueued) return
  canvasFitQueued = true
  requestAnimationFrame(() => {
    canvasFitQueued = false
    fitCanvas()
  })
}

/**
 * The whole page shows without scrolling, on every screen: a page taller (or wider) than the window is drawn
 * smaller until it fits, down to [`CANVAS_FIT_MIN`]. The console keeps its own scrolling output.
 */
function fitCanvas(): void {
  const canvas = el('canvas')
  const inner = canvas?.querySelector<HTMLElement>('.canvas-inner')
  if (!canvas || !inner) return
  if (tab === 'Console') {
    inner.style.zoom = ''
    canvas.classList.remove('is-fitted')
    return
  }
  inner.style.zoom = '1'
  const fit = Math.min(1, canvas.clientHeight / canvas.scrollHeight, canvas.clientWidth / canvas.scrollWidth)
  const zoom = Math.max(CANVAS_FIT_MIN, Math.floor(fit * 1000) / 1000)
  inner.style.zoom = zoom < 1 ? String(zoom) : ''
  canvas.classList.toggle('is-fitted', fit >= CANVAS_FIT_MIN)
}

/** Fits the page again when its content or the window's size changes. */
function watchCanvasFit(): void {
  const canvas = el('canvas')
  const inner = canvas?.querySelector<HTMLElement>('.canvas-inner')
  if (!canvas || !inner) return
  new MutationObserver(scheduleCanvasFit).observe(inner, { childList: true, subtree: true, characterData: true })
  new ResizeObserver(scheduleCanvasFit).observe(canvas)
  scheduleCanvasFit()
}

async function applyUiScale(): Promise<void> {
  const pref = readUiScale()
  const zoom = pref === 'auto' ? await autoUiZoom() : Number(pref)
  if (!Number.isFinite(zoom) || Math.abs(zoom - appliedZoom) < 0.001) return
  appliedZoom = zoom
  try {
    await getCurrentWebview().setZoom(zoom)
  } catch {
    // outside Tauri (vite dev in a browser): CSS zoom is close enough
    document.documentElement.style.zoom = String(zoom)
  }
}

function renderUiScaleControl(): string {
  const current = readUiScale()
  return `<div class="segmented" role="radiogroup" aria-label="${esc(t('Interface size'))}">${UI_SCALE_CHOICES.map(
    ([value, label]) =>
      `<button type="button" class="seg-btn" data-ui-scale="${value}" aria-pressed="${value === current}">${label}</button>`,
  ).join('')}</div>`
}

async function syncWindowMaxState(): Promise<void> {
  try {
    const maximized = await getCurrentWindow().isMaximized()
    const frame = el('app-frame')
    if (frame) frame.classList.toggle('is-maximized', maximized)
    const btn = el<HTMLButtonElement>('win-max-btn')
    if (btn) {
      btn.innerHTML = maximized ? icons.winRestore : icons.winMax
      btn.setAttribute('aria-label', maximized ? t('Restore window') : t('Maximize window'))
      btn.title = maximized ? t('Restore') : t('Maximize')
    }
  } catch {
    // Ignore when running outside Tauri window context
  }
}

function mountShell(): void {
  app.innerHTML = `
    <div class="app-frame" id="app-frame">
      <div class="shell">
        <aside class="rail" aria-label="${esc(t('Launcher navigation'))}">
          <div class="brand" data-tauri-drag-region>
            <img class="brand-logo" src="${logoUrl}" alt="" data-tauri-drag-region>
            <div class="brand-text" data-tauri-drag-region>
              <span class="brand-name" data-tauri-drag-region>Mandy</span>
              <button type="button" class="rail-update-btn" id="rail-update-btn" data-action="check-update" title="${esc(t("Check for updates (Mandy's releases)"))}">
                <span class="rail-update-ver"></span>
              </button>
            </div>
          </div>
          <nav class="rail-nav" role="tablist" aria-orientation="vertical" aria-label="${esc(t('Primary views'))}">
            ${TABS.map(
              item => `
              <button type="button" class="nav-item" id="tab-${item.id}" role="tab"
                data-tab="${item.id}" aria-controls="pane" aria-selected="${item.id === tab}">
                ${item.icon}
                <span class="nav-label">${esc(item.label)}</span>
                <span class="nav-meta">
                  ${item.id === 'Runtimes' ? '<span class="nav-pill" id="nav-badge-runtimes" hidden>0</span>' : ''}
                  ${item.id === 'Setup' ? '<span class="nav-pill" id="nav-badge-setup" hidden>0</span>' : ''}
                  ${item.id === 'Console' ? '<span class="dot live" id="nav-dot-console" hidden></span>' : ''}
                </span>
              </button>`,
            ).join('')}
          </nav>
          <div class="rail-footer">
            <button type="button" class="rail-diag" id="rail-diag" data-action="rail-status" title="${esc(t('Diagnostic mode: this start records the whole crash tracing; the logs folder opens when the game ends.'))}" hidden>
              <span class="dot danger"></span><span>${esc(t('Diagnostic mode'))}</span>
            </button>
            <button type="button" class="rail-status" data-action="rail-status" title="${esc(t('Show details'))}">
              <span class="dot" id="rail-status-dot"></span>
              <span class="rail-status-text" id="rail-status-text" aria-live="polite">${esc(t('Initializing…'))}</span>
              <span class="live-chip" id="topbar-live-chip" hidden>
                <span class="dot live"></span>
                <span class="live-chip-label" id="topbar-live-label"></span>
              </span>
            </button>
            <button type="button" class="rail-link" data-action="open-link" data-link="mandy-releases" title="${esc(t("Mandy's releases"))}">
              ${icons.chat}<span>${esc(t('Releases and news'))}</span>
            </button>
            <div class="rail-pc" id="rail-pc"></div>
          </div>
        </aside>

        <div class="workspace">
          <div class="titlebar" data-tauri-drag-region>
            <div class="win-controls" aria-label="${esc(t('Window controls'))}">
              <button type="button" class="win-btn" data-action="win-min" title="${esc(t('Minimize'))}" aria-label="${esc(t('Minimize window'))}">${icons.winMin}</button>
              <button type="button" class="win-btn" id="win-max-btn" data-action="win-max" title="${esc(t('Maximize'))}" aria-label="${esc(t('Maximize window'))}">${icons.winMax}</button>
              <button type="button" class="win-btn close" data-action="win-close" title="${esc(t('Close'))}" aria-label="${esc(t('Close window'))}">${icons.winClose}</button>
            </div>
          </div>
          <main class="canvas" id="canvas">
            <div class="canvas-inner">
              <header class="page-head">
                <div class="page-head-text">
                  <h1 class="page-title" id="topbar-title">${esc(t('Play'))}</h1>
                  <p class="page-meta" id="topbar-meta"></p>
                </div>
                <div class="page-actions" id="page-actions"></div>
              </header>
              <div class="update-banner" id="update-banner" role="region" aria-label="${esc(t('Mandy update'))}" hidden></div>
              <div class="notice" id="notice" role="status" hidden></div>
              <div id="pane" role="tabpanel"></div>
            </div>
          </main>
        </div>
      </div>
    </div>

    <div class="drawer-backdrop" id="drawer-backdrop"></div>
    <aside class="palette-drawer" id="palette-drawer" role="dialog" aria-label="${esc(t('Palette Studio'))}" aria-hidden="true">
      <div class="drawer-head">
        <span class="drawer-head-title">${icons.palette}<span>${esc(t('Palette Studio'))}</span></span>
        <button type="button" class="btn sm icon-only ghost" data-action="close-palette" aria-label="${esc(t('Close Palette Studio'))}">${icons.close}</button>
      </div>
      <div class="drawer-body" id="palette-drawer-body"></div>
      <div class="drawer-foot">
        <button type="button" class="btn sm" id="palette-reset-btn" data-action="palette-reset">${esc(t('Reset'))}</button>
        <button type="button" class="btn sm primary" data-action="palette-copy">${icons.copy}<span>${esc(t('Copy CSS Tokens'))}</span></button>
      </div>
    </aside>`
}

async function main(): Promise<void> {
  mountShell()
  boot = await invoke<Bootstrap>('bootstrap')
  config = boot.config
  config.language ??= ''
  // The texts were picked from the window's copy of the Language setting: keep it current, and reload once when the
  // config names another language (the config was edited, or the window lost its copy).
  if (rememberLanguage(config.language)) {
    try {
      if (sessionStorage.getItem('mandy.languageReloaded') !== '1') {
        sessionStorage.setItem('mandy.languageReloaded', '1')
        window.location.reload()
        return
      }
    } catch {
      // No session storage: stay in the language shown rather than risk reloading again and again.
    }
  } else {
    try {
      sessionStorage.removeItem('mandy.languageReloaded')
    } catch {
      // Nothing to forget.
    }
  }
  definitions = new Map(boot.definitions.map(def => [def.key, def]))

  await Promise.all([
    listen<ProcessStatus>('process-status', ({ payload }) => {
      const wasActive = !!process?.active
      process = payload
      if (process.active && !wasActive) resetLiveMetrics(process.kind)
      // The Language row's Reload now waits for the process to stop.
      if (process.active !== wasActive && tab === 'Settings' && settingsTab === 'game') {
        refreshSettingsViewPreservingFocus()
      }
      if (!process.active) {
        stopping = false
        telemetry.startedAt = null
        setNotice(process.message, process.failed)
        if (process.kind === 'play') void refreshSettings()
      }
      // Prepare the PC's buttons (check files, diagnostic start) follow whether something runs.
      if (tab === 'Setup' && wasActive !== process.active) renderPane()
      // The recommend card's Apply / No thanks wait for the game to end: redraw them when that changes.
      if (tab === 'Play' && wasActive !== process.active) updateQuickGraphics()
      updateChrome()
    }),
    listen<LogLine[]>('process-log', ({ payload }) => {
      const ts = formatTimestamp()
      const currentKind = process?.kind
      const stamped: StoredLogLine[] = payload.map(line => {
        ingestLogMetrics(line)
        const looksShader =
          currentKind === 'shaders' ||
          /^(?:PROGRESS |programs\s+\d+|containers\s+\d+|DXIL\s+|replaced\s+\d+)/i.test(line.text.trim())
        return {
          ...line,
          category: looksShader ? 'shaders' : 'game',
          timestamp: ts,
        }
      })
      logLines.push(...stamped)
      if (logLines.length > MAX_LOG_LINES) {
        logLines.splice(0, logLines.length - MAX_LOG_LINES)
      }
      updateConsoleFilterCounts()
      if (tab === 'Console') appendConsoleLines(stamped)
    }),
    listen<LauncherStats>('launcher-stats', ({ payload }) => {
      stats = payload ?? {}
      updateFactsBar()
    }),
    listen<RuntimeProgress>('runtime-progress', ({ payload }) => {
      runtimeProgress = payload
      updateTopbarLiveChip()
      if (tab === 'Runtimes') drawRuntimeProgress()
    }),
    listen<GameFilesProgress>('gamefiles-progress', ({ payload }) => {
      fileCheckProgress = payload
      updateFileCheckProgress()
    }),
    listen<UpdateProgress>('update-progress', ({ payload }) => {
      updateProgress = payload
      drawUpdateUi()
    }),
  ])

  applyThemeToDocument(config.theme)
  wireEvents()
  renderPane()
  updateFactsBar()
  void invoke<LauncherStats>('launcher_stats')
    .then(result => {
      stats = result ?? {}
      updateFactsBar()
    })
    .catch(() => {
      // No record yet: the card shows its dashes.
    })
  void syncWindowMaxState()
  void applyUiScale()
  window.addEventListener('resize', () => {
    void syncWindowMaxState()
    void applyUiScale()
    scheduleCanvasFit()
  })
  watchCanvasFit()

  if (boot.notice) {
    setNotice(boot.notice + '\n' + boot.configPath, true)
  }

  void refreshReady()
  void refreshSettings()
  void refreshBindings()
  if (config.paths.leonidaExe) {
    void refreshRuntimes(false).then(autoInstallRuntimes)
  }
  drawUpdateUi()
  window.setTimeout(() => {
    void checkForUpdates(false)
  }, 1200)

  // First start: open PC Setup once so new users see the recommended fixes.
  let setupSeen = true
  try {
    setupSeen = localStorage.getItem('mandy.setupSeen') === '1'
    localStorage.setItem('mandy.setupSeen', '1')
  } catch {
    // No storage: skip the first-run jump.
  }
  if (!setupSeen) selectTab('Setup')
  else void refreshSetup()
  void refreshFgTools()
  void refreshRecommend()

  void invoke<Hardware>('hardware_info')
    .then(result => {
      hardware = result
      applyMfgDefault()
      // The rail's "This PC" block shows on every tab, not only Play.
      const rail = el('rail-pc')
      if (rail) rail.innerHTML = renderRailPcInner()
      if (tab === 'Play') {
        updateFactsBar()
        updateQuickGraphics()
      } else if (tab === 'Settings' && settingsTab === 'upscaling') {
        drawSettingsTabContent()
      }
      const meta = el('topbar-meta')
      if (meta && tab === 'Play') meta.textContent = getTopbarSubtitle()
    })
    .catch(error => setNotice(error, true))
}

void main().catch(error => setNotice(error, true))
