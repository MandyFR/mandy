import { t } from '../i18n/index.svelte'
import type { PlayScreen } from './playScreen'
import { mmss } from './playView'
import type { RunState } from './run'

/** The dot of the status chip: green, pink and blinking, orange, grey. */
export type ChipTone = 'ok' | 'busy' | 'warn' | 'idle'

/** The percentage of the step in progress, or null when the total is not known. */
function percent(run: RunState): number | null {
  if (run.kind !== 'preparing' || run.done === null || run.total === null || run.total <= 0) return null
  return Math.round(Math.min(1, Math.max(0, run.done / run.total)) * 100)
}

/** The top bar's status chip (INVENTORY 4, chip column) for the screen PLAY shows. */
export function statusChip(
  screen: PlayScreen,
  run: RunState,
  sessionSecs: number | null,
): { text: string; tone: ChipTone } {
  switch (screen) {
    case 'ready':
    case 'update-ready':
      return { text: t('chip.ready'), tone: 'ok' }
    case 'first-start':
    case 'new-driver':
      return { text: t('chip.not_ready'), tone: 'idle' }
    case 'may-compile':
      // Neither Ready (green) nor a warning: the launcher cannot tell whether the game compiles first.
      return { text: t('chip.may_compile'), tone: 'idle' }
    case 'compiling-shaders': {
      const pct = percent(run)
      return { text: pct === null ? t('chip.compiling_unknown') : t('chip.compiling', { pct }), tone: 'busy' }
    }
    case 'compiling-pipelines': {
      // The step under way by its name, as PLAY's steps say it (Shaders, then Pipelines): a Compile only, a first
      // start and a new driver's PLAY alike.
      const pct = percent(run)
      return {
        text: pct === null ? t('chip.compiling_pipelines_unknown') : t('chip.compiling_pipelines', { pct }),
        tone: 'busy',
      }
    }
    case 'starting':
      return { text: t('chip.starting'), tone: 'busy' }
    case 'stopping':
      return { text: t('chip.stopping'), tone: 'busy' }
    case 'playing':
      // No time while the window is not seen (the clock stands still): no stale number.
      if (sessionSecs === null) return { text: t('chip.playing_no_time'), tone: 'ok' }
      return { text: t('chip.playing', { time: mmss(sessionSecs) }), tone: 'ok' }
    case 'failed':
      // A refused start is no run: nothing failed, the game never opened.
      if (run.kind === 'failed' && run.refused) return { text: t('chip.not_started'), tone: 'idle' }
      return { text: t('chip.last_failed'), tone: 'warn' }
    case 'first-run':
      return { text: t('chip.setup_needed'), tone: 'idle' }
  }
}
