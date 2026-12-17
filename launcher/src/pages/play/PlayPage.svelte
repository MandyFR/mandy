<script lang="ts">
  import { tick } from 'svelte'
  import { t, tBackend } from '../../lib/i18n/index.svelte'
  import { useNavigate, useStores } from '../../lib/state/context'
  import { gameRecommendation } from '../../lib/state/gameRecommendation'
  import type { PlayScreen } from '../../lib/state/playScreen'
  import {
    compileFraction,
    compileSteps,
    headlineId,
    isSummaryScreen,
    notOpacity,
    shownRun,
  } from '../../lib/state/playView'
  import { takeFirstSetupVisit } from '../../lib/state/setupSeen'
  import { setupIssues } from '../../lib/state/setupView'
  import PlayButton from '../../lib/ui/PlayButton.svelte'
  import CrashNotice from './CrashNotice.svelte'
  import FirstRun from './FirstRun.svelte'
  import Headline from './Headline.svelte'
  import Logo from './Logo.svelte'
  import { CTA_IN_DELAY_MS, CTA_IN_MS, EASE_OUT, canAnimate, type PanelPhase } from './motion'
  import { portal } from './portal'
  import QuickSettings from './QuickSettings.svelte'
  import RecommendCard from './RecommendCard.svelte'
  import RecommendedHint from './RecommendedHint.svelte'
  import StatusLine from './StatusLine.svelte'
  import UnderLine from './UnderLine.svelte'

  const stores = useStores()
  const { run, prepare, settings, session, motion, setup, runtimes, recommend } = stores

  // The first-run panel stays until its Continue is pressed: the screen of the stores leaves first-run as soon as both
  // paths are good, and the player should see the two steps done first.
  let held = $state(false)
  $effect(() => {
    if (stores.screen === 'first-run') held = true
  })
  const screen = $derived<PlayScreen>(held ? 'first-run' : stores.screen)

  const steps = $derived(compileSteps(prepare.state))
  /** The run as the steps show it: a new driver's shaders phase is the start of its one step (`shownRun`). */
  const shown = $derived(shownRun(run.state, prepare.state))
  /**
   * Runtime packages are installing (at start, or by hand): PLAY and "Compile only" wait, as legacy did
   * (`runtimeBusy`), and the under line says what installs. The backend would refuse the start anyway.
   */
  const installing = $derived(
    runtimes.busy ? tBackend(runtimes.progress?.message ?? '') || t('runtimes.progress.preparing') : null,
  )
  /**
   * "Compile only" waits for what PLAY waits for: runtime packages installing, an NVIDIA profile run, or a recommend
   * answer writing the settings file.
   */
  const compileWaits = $derived(runtimes.busy || stores.profileActive.current || recommend.busy)
  function compileOnly(): void {
    if (!compileWaits) void run.prepare()
  }

  /** PC SETUP's rows to fix: the same rows as the tab's badge. */
  const problems = $derived(setupIssues(stores).map((row) => row.title))
  const failed = $derived(run.state.kind === 'failed' ? run.state : null)
  /**
   * A recommend answer may be writing settings.ini (the run store refuses PLAY too), or an NVIDIA profile run is active
   * (the backend would refuse the start, as the update and the runtimes wait for it): PLAY waits; Stop never waits.
   */
  const playWaits = $derived(
    (recommend.busy || stores.profileActive.current) && (run.state.kind === 'ready' || run.state.kind === 'failed'),
  )

  let drawerOpen = $state(false)

  /** The shell owns the route (with its view transition and the intro's guard). */
  const navigate = useNavigate()

  function openConsole(): void {
    navigate('console')
  }

  async function exportLogs(): Promise<void> {
    try {
      // The store says where the zip went (or why it did not): the page adds nothing.
      await setup.saveLogs()
    } catch {
      // The store raised an error notice already.
    }
  }

  /** The focused control went away with its panel (first run) or notice (crash): PLAY takes the focus. */
  async function focusPlay(): Promise<void> {
    await tick()
    if (document.activeElement && document.activeElement !== document.body) return
    root?.querySelector<HTMLButtonElement>('button.play')?.focus()
  }

  function allSettings(): void {
    drawerOpen = false
    navigate('settings')
  }

  // The panel the page sits in: the intro hides it (wait), then lets it in (enter).
  let root = $state<HTMLElement>()
  let phase = $state<PanelPhase>('unknown')
  $effect(() => {
    const panel = root?.closest('.page')
    if (!panel) return
    const read = (): void => {
      phase = panel.classList.contains('wait') ? 'wait' : panel.classList.contains('enter') ? 'enter' : 'none'
    }
    read()
    const observer = new MutationObserver(read)
    observer.observe(panel, { attributes: true, attributeFilter: ['class'] })
    return () => observer.disconnect()
  })

  // The PLAY block (or the first-run panel) comes in a little after the interface does.
  let entering = $state<HTMLElement>()
  $effect(() => {
    if (phase !== 'enter' || !motion.animate || !canAnimate(entering)) return
    entering.animate(
      [
        { opacity: 0, transform: 'translateY(18px)' },
        { opacity: 1, transform: 'none' },
      ],
      {
        duration: CTA_IN_MS,
        delay: CTA_IN_DELAY_MS,
        easing: EASE_OUT,
        fill: 'backwards',
      },
    )
  })
</script>

<div class="page-play" bind:this={root}>
  <Logo />

  <div class="notices" use:portal={'[data-notice-slot]'}>
    {#if failed}
      <CrashNotice
        run={failed}
        reachedPlaying={run.reachedPlaying}
        onconsole={openConsole}
        onexport={exportLogs}
        onpaths={() => navigate('settings', 'paths')}
        ondismiss={() => {
          run.dismiss()
          void focusPlay()
        }}
      />
    {/if}
    <!-- Not shown: the game's recommendation contradicts the launcher's own (gameRecommendation.ts). -->
    {#if gameRecommendation.shown}
      <RecommendCard />
    {/if}
  </div>

  <div class="copy" class:first-run={screen === 'first-run'}>
    <Headline text={t(headlineId(screen))} notOpacity={notOpacity(shown, steps)} animate={motion.animate} {phase} />
  </div>

  {#if screen === 'first-run'}
    <FirstRun
      bind:el={entering}
      oncontinue={() => {
        held = false
        // The very first Continue goes on to PC SETUP, once: the checks and fixes a new PC needs (the previous
        // launcher opened it on its first opening). Later ones stay on PLAY.
        if (takeFirstSetupVisit()) navigate('setup')
        else void focusPlay()
      }}
    />
  {:else}
    <div class="cta" bind:this={entering}>
      <StatusLine
        {screen}
        run={shown}
        prepare={prepare.state}
        {problems}
        waiting={compileWaits}
        oncompile={compileOnly}
        onsetup={() => navigate('setup')}
      />
      <PlayButton
        {screen}
        progress={compileFraction(shown)}
        disabled={playWaits || runtimes.busy}
        onplay={() => void run.play()}
        onstop={() => void run.stop()}
      />
      <UnderLine
        {screen}
        run={shown}
        config={settings.config}
        values={settings.values}
        sessionSecs={session.secs}
        {installing}
        onchange={() => (drawerOpen = true)}
        oncancel={() => void run.stop()}
      />
      {#if isSummaryScreen(screen) && !installing}
        <RecommendedHint waits={run.active || stores.profileActive.current || recommend.busy} />
      {/if}
    </div>
  {/if}

  <QuickSettings open={drawerOpen} onclose={() => (drawerOpen = false)} onsettings={allSettings} />
</div>

<style>
  .page-play {
    position: absolute;
    inset: 0;
  }
  /* In the notice host's slot (portal): one column with the notices the stores raise, page cards first. */
  .notices {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  /* No card, no row (and no gap): :empty never matched, the blocks leave text and anchor nodes in it. */
  .notices:not(:has(*)) {
    display: none;
  }
  .copy {
    position: absolute;
    left: var(--page-margin);
    bottom: var(--copy-bottom);
    width: var(--copy-w);
  }
  .copy.first-run {
    width: var(--copy-w-first-run);
  }
  .cta {
    position: absolute;
    right: var(--page-margin);
    bottom: var(--cta-bottom);
    width: var(--play-w);
    display: flex;
    flex-direction: column;
    gap: var(--play-gap);
  }
</style>
