<script lang="ts">
  import { formatCount, formatLeft } from '../../lib/i18n/format'
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import { compileFraction, isSummaryScreen, mmss, quickSummary } from '../../lib/state/playView'
  import type { PlayScreen } from '../../lib/state/playScreen'
  import type { RunState } from '../../lib/state/run'
  import type { Config, Values } from '../../lib/backend/types'
  import Lnk from './Lnk.svelte'

  let {
    screen,
    run,
    config,
    values,
    sessionSecs,
    installing = null,
    onchange,
    oncancel,
  }: {
    screen: PlayScreen
    run: RunState
    config: Config
    values: Values
    /**
     * Seconds since the game started playing: the session clock (`SessionClock`), the one 1 Hz source the status chip
     * reads too; it ticks only while the game plays and the window is seen. Null while the window is not seen: no time
     * is shown then, rather than a number standing still.
     */
    sessionSecs: number | null
    /** What the runtime install in progress says (PLAY waits for it); null when none runs. */
    installing?: string | null
    /** "Change" and "Settings for next start": open the quick settings. */
    onchange: () => void
    /** "Cancel": stop the compile. */
    oncancel: () => void
  } = $props()

  const summarised = $derived(isSummaryScreen(screen))
  const compiling = $derived(screen === 'compiling-shaders' || screen === 'compiling-pipelines')

  /** A text with one number made bold: the id's text is cut where the number goes. */
  function around(id: MessageId, bold: string, values: Record<string, string>): [string, string] {
    const marker = '\u0001'
    const [before = '', after = ''] = t(id, { ...values, [bold]: marker }).split(marker)
    return [before, after]
  }

  const progress = $derived.by(() => {
    if (run.kind !== 'preparing' || compileFraction(run) === null || run.done === null || run.total === null)
      return null
    const id = run.step === 'shaders' ? 'play.under.shaders_progress' : 'play.under.pipelines_progress'
    const [before, after] = around(id, 'done', { total: formatCount(run.total) })
    return { before, done: formatCount(run.done), after }
  })
  // 0 s: the game does not know the time left yet (or all is made): only the count is shown.
  const left = $derived(run.kind === 'preparing' && run.secondsLeft ? formatLeft(run.secondsLeft) : null)
  const session = $derived(around('play.under.session', 'time', {}))
</script>

<div class="under tnum" data-testid="under-line">
  {#if summarised}
    <!-- PLAY waits while runtime packages install: the line says what installs instead of the summary. -->
    <span>{installing ?? quickSummary(config, values)}</span>
    <Lnk onclick={onchange}>{t('play.under.change')}</Lnk>
  {:else if compiling}
    <span>
      {#if progress}{progress.before}<b>{progress.done}</b>{progress.after}{/if}
      {progress && left ? ' · ' : ''}
      {#if left}{left}{/if}
      <!-- From "Starting Play" to the first count: the PC SETUP shaders row's word for the same moment. -->
      {#if !progress && !left}{t('setup.shaders.preparing')}{/if}
    </span>
    <Lnk onclick={oncancel}>{t('play.under.cancel')}</Lnk>
  {:else if screen === 'starting'}
    <span>{t('play.under.opening')}</span>
  {:else if screen === 'playing'}
    <!-- No time while the window is not seen: the text part stays, empty, so the link keeps its place at the right. -->
    <span>
      {#if sessionSecs !== null}{session[0]}<b>{mmss(sessionSecs)}</b>{session[1]}{/if}
    </span>
    <Lnk onclick={onchange}>{t('play.under.next_start')}</Lnk>
  {/if}
</div>
{#if compiling}
  <!-- Players took the idle graphics card for a fault, and did not dare to stop a long compile. -->
  <p class="note" data-testid="compile-note">{t('play.under.compile_note')}</p>
{/if}

<style>
  .under {
    min-height: 18px;
    font-size: var(--fs-control);
    color: var(--mute);
    display: flex;
    justify-content: space-between;
    gap: 10px;
  }
  .note {
    margin: 0;
    font-size: var(--fs-control);
    line-height: 1.4;
    color: var(--mute);
  }
  b {
    color: var(--fg);
    font-weight: var(--fw-label);
  }
</style>
