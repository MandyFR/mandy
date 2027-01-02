// What the PLAY page shows, as pure functions of the stores' values (INVENTORY 3.1, 4): the headline, the compile steps,
// the "(Not)" word's opacity, and the summary under the button.

import type { Config, PrepareState, Values } from '../backend/types'
import { t, tBackend, tId, tn, type MessageId } from '../i18n/index.svelte'
import { choiceId } from '../settings/choices'
import { PS5_PRO, graphicsPreset } from '../settings/profile'
import { onLinux, onMac } from '../util'
import { gameSaid } from './gameSaid'
import type { PlayScreen } from './playScreen'
import { crashMessageId, type RunState } from './run'

/** The message id of the headline of a screen; a word that starts with "(" is drawn outlined. */
export function headlineId(screen: PlayScreen): MessageId {
  switch (screen) {
    case 'ready':
    case 'update-ready':
    case 'failed':
      return 'play.headline.ready'
    case 'first-start':
    case 'new-driver':
    case 'compiling-shaders':
    case 'compiling-pipelines':
      return 'play.headline.not_ready'
    case 'may-compile':
      return 'play.headline.ready'
    case 'starting':
      return 'play.headline.starting'
    case 'stopping':
      return 'play.headline.stopping'
    case 'playing':
      return 'play.headline.playing'
    case 'first-run':
      return 'play.headline.welcome'
  }
}

/**
 * A new driver alone recompiles the pipelines only (the translated shaders stay: the game only reads them back first,
 * shown as the start of the pipelines step, `shownRun`, unless the driver changes a value the shaders' cache key holds:
 * then they are translated again under that one step); every other start does both steps. A new driver with a new exe
 * is `not_prepared`, not `new_driver` (the backend's `prepare_state`): the new exe may translate the shaders again, so
 * both steps show.
 */
export function compileSteps(prepare: PrepareState): 1 | 2 {
  return prepare === 'new_driver' ? 1 : 2
}

/**
 * The 0..1 share of the step in progress; null when the backend has not said (no total, or none yet). A step with
 * nothing to do (0 of 0: a first start whose every pipeline was made before) is complete.
 */
export function compileFraction(run: RunState): number | null {
  if (run.kind !== 'preparing' || run.done === null || run.total === null) return null
  if (run.total <= 0) return 1
  if (run.share !== undefined) return Math.min(1, Math.max(0, run.share / 1000))
  return Math.min(1, Math.max(0, run.done / run.total))
}

/** The step under way (0-based among `steps`) and how far it is; null when nothing is compiling. */
export function stepProgress(run: RunState, steps: 1 | 2): { step: number; fraction: number } | null {
  if (run.kind !== 'preparing') return null
  return { step: run.step === 'shaders' ? 0 : steps - 1, fraction: compileFraction(run) ?? 0 }
}

/**
 * The run as the screens show it. A new driver's compile has one step, Pipelines (`compileSteps`): the game still goes
 * over its translated shaders first, but a new driver keeps them (their cache key follows the translator, not the
 * driver version: `leonida-gpu` `shader_cache`), so it only reads them back. That phase is the start of the pipelines
 * step, with no count yet: no shaders chip or count, and no fade that jumps back when the pipelines start. The key also
 * holds two values the device reports (the largest shader-visible view heap the driver accepts, and the wave mode): a
 * driver that changes one of them has every shader translated again, which then shows under that one step, with no
 * count, for the whole translation.
 */
export function shownRun(run: RunState, prepare: PrepareState): RunState {
  if (run.kind !== 'preparing' || run.step !== 'shaders' || compileSteps(prepare) !== 1) return run
  return { ...run, step: 'pipelines', done: null, total: null, secondsLeft: null }
}

/** The opacity of the outlined "(Not)": it fades from 1 to 0.4 over the compile (INVENTORY 4: .862 at 46 % of step 1 of 2). */
export function notOpacity(run: RunState, steps: 1 | 2): number {
  const progress = stepProgress(run, steps)
  if (!progress) return 1
  return 1 - (0.6 * (progress.step + progress.fraction)) / steps
}

/** "2560 × 1440" is "1440p" (the height); the automatic size is "Auto"; anything else stays as written. */
export function resolutionLabel(resolution: string): string {
  const size = /^\s*(\d+)\s*[x×]\s*(\d+)\s*$/i.exec(resolution)
  if (size) return `${size[2]}p`
  const value = resolution.trim().toLowerCase()
  if (value === '' || value === 'default' || value === 'auto') return t('play.summary.auto')
  return resolution
}

const UPSCALERS: Record<string, string> = { dlss: 'DLSS', fsr: 'FSR', dittosr: 'DittoSR', xess: 'XeSS' }

/** A choice's label in the language, else the backend's value with its first letter capitalised. */
export function choiceLabel(key: string, value: string, fallback?: string): string {
  return tId(choiceId(key, value), fallback ?? value.charAt(0).toUpperCase() + value.slice(1))
}

/** The screens whose under line shows the settings summary (with its "Change" link). */
export function isSummaryScreen(screen: PlayScreen): boolean {
  return (
    screen === 'ready' ||
    screen === 'update-ready' ||
    screen === 'failed' ||
    screen === 'first-start' ||
    screen === 'new-driver' ||
    screen === 'may-compile'
  )
}

const PRESETS: Record<string, string> = { 'series-s': 'Series S', 'series-x': 'Series X', [PS5_PRO]: 'PS5 Pro' }

/** "Series X · 1440p · DLSS Quality · FG 2×": what the next start will use. */
export function quickSummary(config: Config, values: Values): string {
  const profile = graphicsPreset(config.launch, values)
  const preset = PRESETS[profile] ?? profile
  const upscaler = values.upscaler ?? 'default'
  const mode = values.upscaler_mode ?? 'default'
  const auto = t('play.summary.auto')

  let scaling: string
  if (upscaler === 'off') {
    scaling = choiceLabel('upscaler_mode', 'native', 'Native')
  } else {
    const name = upscaler === 'default' ? auto : choiceLabel('upscaler', upscaler, UPSCALERS[upscaler])
    const how = mode === 'default' ? auto : choiceLabel('upscaler_mode', mode)
    scaling = name === auto && how === auto ? auto : `${name} ${how}`
  }

  // (A Mac has no other.)
  const engine = config.launch.engine === 'native' && !onMac() ? [t('play.summary.native')] : []
  // First: the player who turned the mods off for a try must not wonder later where they went.
  if (config.launch.withoutMods) engine.unshift(t('play.summary.no_mods'))
  const parts = [...engine, preset, resolutionLabel(config.launch.resolution), scaling]
  const generation = values.frame_generation ?? 'default'
  if (generation !== 'default' && generation !== 'off') parts.push(`FG ${generation.replace(/x$/i, '×')}`)
  return parts.join(' · ')
}

/** 754 seconds as "12:34" (minutes are not wrapped into hours). */
export function mmss(secs: number): string {
  const total = Math.max(0, Math.floor(secs))
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`
}

type Failed = Extract<RunState, { kind: 'failed' }>

/** What to try after the card was lost, by its maker; Linux has one text for all (its drivers, and Proton). */
const LOST_CARD: Partial<Record<number, MessageId>> = {
  0x10de: 'play.notice.lost_nvidia',
  0x1002: 'play.notice.lost_amd',
  0x8086: 'play.notice.lost_intel',
}

/**
 * The whole minutes a crashed run was played, to say "after N min of play"; null when that is not known or not worth
 * saying: less than a minute, no time given, or a run that never reached playing (its `playedSecs` then counts the
 * compile or the start, not play).
 */
export function crashMinutes(run: Failed, reachedPlaying: boolean): number | null {
  if (!reachedPlaying || run.playedSecs === null || run.playedSecs < 60) return null
  return Math.floor(run.playedSecs / 60)
}

/**
 * The body of the crash notice: the reason in the language (by its id), then the minutes played, then the mods to try without. What the game itself
 * gave up with comes before any reason. The reason "other" is what the backend said in its own words (an assertion's advice, a refused start), so that text wins over the id's
 * general one; it is in the language when the backend's table has it (`tBackend`). A refused start the backend gave no
 * words for says so: the game never ran, so no crash sentence fits it. A card that was lost has the advice of its maker
 * (`vendor`, its PCI number): what helps one is wrong for another. Where its clocks are raised, that is said in its
 * place: a player's card stopped at one place every time with them, whatever else was tried, and never without. Of a run in
 * which a file of the game was found damaged that alone is told: whatever it stopped on, nothing else helps before.
 */
export function crashBody(run: Failed, reachedPlaying: boolean, vendor?: number | null): string {
  const said = run.message.trim() !== ''
  if (run.refused && !said) return t('play.notice.start_refused_unknown')
  if (run.refused && run.message.startsWith('[installing] ')) return t('play.notice.installing')
  const windows = notStarted(run)
  if (windows !== null) return t('play.notice.exe_not_started', { reason: windows })
  const minutes = crashMinutes(run, reachedPlaying)
  if (run.damagedFile) {
    const parts = [t('play.notice.damaged_file', { file: run.damagedFile })]
    if (minutes !== null) parts.push(tn('play.notice.after_minutes', minutes))
    return parts.join(' ')
  }
  const own = run.reason === 'other' && said
  const reason = run.said
    ? gameSaid(run.said)
    : run.smoothMotion || run.nvidiaCompiler
      ? t(run.smoothMotion ? 'play.notice.smooth_motion' : 'play.notice.nvidia_compiler')
      : run.driver && run.reason === 'access_violation'
        ? t('play.notice.in_driver', { module: run.driver })
        : run.reason === 'fail_fast' && onLinux()
          ? t('play.notice.fail_fast_linux')
          : run.native && run.reason === 'not_responding'
            ? t('native.not_responding')
            : own
              ? tBackend(run.message)
              : tId(crashMessageId(run.processKind, run.reason), run.message)
  const parts = [reason]
  if (run.removed) parts.push(t('play.notice.removed_why', { why: run.removed }))
  if (minutes !== null) parts.push(tn('play.notice.after_minutes', minutes))
  const lost = run.reason === 'device_lost' && !run.said
  const advice = lost ? (onLinux() ? 'play.notice.lost_linux' : LOST_CARD[vendor ?? 0]) : undefined
  if (lost && run.raisedClocks) parts.push(t('play.notice.lost_raised', { clocks: run.raisedClocks }))
  else if (lost && run.removed?.includes('0x887A002B')) parts.push(t('play.notice.lost_denied'))
  else if (advice) parts.push(t(advice))
  if (run.shortFile) parts.push(t('play.notice.short_file', { file: run.shortFile }))
  if (run.modAtFault) parts.push(t('play.notice.mod_at_fault', { mod: run.modAtFault }))
  else if (run.mods?.length) parts.push(t('play.notice.mods_loaded', { mods: run.mods.join(', ') }))
  return parts.join(' ')
}

/** A start refused for a path never chosen (config.rs `NOT_SET`, always in English): Settings › Game & Paths mends it. */
export function missingPath(run: Failed): boolean {
  return run.refused === true && run.message.includes('is not set. Choose it in Settings → Game & Paths')
}

/** Why Windows did not start leonida.exe, in its own words (process.rs `execute`); null for any other end. */
function notStarted(run: Failed): string | null {
  return /^Starting leonida\.exe: (.+?)\.? \(os error \d+\)$/s.exec(run.message)?.[1] ?? null
}

/** The game never opened: its start was refused, the card or the processor cannot run it, or it gave up before it played. */
export function neverOpened(run: Failed, reachedPlaying: boolean): boolean {
  return (
    run.refused === true ||
    notStarted(run) !== null ||
    run.reason === 'unsupported_gpu' ||
    run.reason === 'old_processor' ||
    (run.said !== undefined && !reachedPlaying)
  )
}

/**
 * The body of the notice of a recommend answer (Apply, "Not now") that failed, in the language: process.rs's sentences
 * (`recommend`, `answer_failed`) said again, with leonida.exe's own last stderr line kept as it is. Any other text is the
 * backend's own (translated when its table has it).
 */
export function recommendFailureBody(message: string): string {
  const answer = /^leonida\.exe recommend --(?:apply|decline) (.*)$/s.exec(message.trim())?.[1]
  if (answer !== undefined) {
    const limit = /^did not answer within (\d+) s$/.exec(answer)
    if (limit) return t('play.notice.recommend_timeout', { seconds: limit[1] ?? '' })
    const said = /^failed: (.+)$/s.exec(answer)
    if (said) return t('play.notice.recommend_said', { reason: tBackend(said[1] ?? '') })
    const code = /^failed \(exit code (-?\d+)\)$/.exec(answer)
    if (code) return t('play.notice.recommend_exit', { code: code[1] ?? '' })
    if (answer === 'failed') return t('play.notice.recommend_stopped')
  }
  return tBackend(message)
}
