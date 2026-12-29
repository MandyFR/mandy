<script lang="ts">
  import { tick } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useNavigate, useStores } from '../../lib/state/context'
  import { gameRecommendation } from '../../lib/state/gameRecommendation'
  import { playControl } from '../../lib/state/playControl'
  import type { PlayScreen } from '../../lib/state/playScreen'
  import { compileSteps, headlineId, isSummaryScreen, notOpacity } from '../../lib/state/playView'
  import { setupIssues } from '../../lib/state/setupView'
  import { onMac } from '../../lib/util'
  import PlayButton from '../../lib/ui/PlayButton.svelte'
  import NativeBadge from '../../app/NativeBadge.svelte'
  import EngineChoice from './EngineChoice.svelte'
  import FirstRun from './FirstRun.svelte'
  import Headline from './Headline.svelte'
  import Logo from './Logo.svelte'
  import { CTA_IN_DELAY_MS, CTA_IN_MS, EASE_OUT, canAnimate, type PanelPhase } from './motion'
  import PlayersNow from './PlayersNow.svelte'
  import { portal } from './portal'
  import QuickSettings from './QuickSettings.svelte'
  import RecommendCard from './RecommendCard.svelte'
  import RecommendedHint from './RecommendedHint.svelte'
  import RunNotice from './RunNotice.svelte'
  import SavesDrawer from './SavesDrawer.svelte'
  import LastGameLine from './LastGameLine.svelte'
  import SavesLine from './SavesLine.svelte'
  import StatusLine from './StatusLine.svelte'
  import UnderLine from './UnderLine.svelte'

  const stores = useStores()
  const { run, prepare, settings, session, motion, recommend } = stores
  /** The PLAY button's state, the one the bar of the other pages shows too. */
  const control = playControl(stores)

  const screen = $derived<PlayScreen>(stores.screen)

  const steps = $derived(compileSteps(prepare.state))
  /** The run as the steps show it: a new driver's shaders phase is the start of its one step (`shownRun`). */
  const shown = $derived(control.run)
  /** While runtime packages install the under line says what installs. */
  const installing = $derived(control.installing)
  function compileOnly(): void {
    if (!control.compileWaits) void run.prepare()
  }

  /** PC SETUP's rows to fix: the same rows as the tab's badge. */
  const problems = $derived(setupIssues(stores).map((row) => row.title))

  let drawerOpen = $state(false)
  let savesOpen = $state(false)

  /** The shell owns the route (with its view transition and the intro's guard). */
  const navigate = useNavigate()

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
    <RunNotice ondismissed={() => void focusPlay()} />
    <!-- Not shown: the game's recommendation contradicts the launcher's own (gameRecommendation.ts). -->
    {#if gameRecommendation.shown}
      <RecommendCard />
    {/if}
  </div>

  <div class="copy" class:first-run={screen === 'first-run'}>
    <div class="engine-badge"><NativeBadge /></div>
    <Headline text={t(headlineId(screen))} notOpacity={notOpacity(shown, steps)} animate={motion.animate} {phase} />
    {#if isSummaryScreen(screen)}
      <PlayersNow />
    {/if}
  </div>

  {#if screen === 'first-run' && stores.selfInstall.shown}
    <!-- The install box is up: the steps come after it (Mandy starts again from where it was installed). -->
  {:else if screen === 'first-run'}
    <FirstRun
      bind:el={entering}
      oncontinue={() => {
        stores.firstSteps.close()
        void focusPlay()
      }}
    />
  {:else}
    <div class="cta" bind:this={entering}>
      {#if stores.engine.offered && isSummaryScreen(screen)}
        <EngineChoice />
      {/if}
      {#if stores.engine.leftOut && isSummaryScreen(screen)}
        <p class="left-out" data-testid="native-left-out">{t('native.left_out')}</p>
      {/if}
      {#if stores.engine.held && isSummaryScreen(screen)}
        <p class="left-out" data-testid="native-held">{t('native.held')}</p>
      {/if}
      {#if stores.engine.gone && isSummaryScreen(screen)}
        <p class="left-out" data-testid="native-gone">{t('native.gone')}</p>
      {/if}
      <StatusLine
        {screen}
        run={shown}
        prepare={prepare.state}
        {problems}
        waiting={control.compileWaits}
        native={stores.engine.native}
        oncompile={compileOnly}
        onsetup={() => navigate('setup')}
      />
      <PlayButton
        {screen}
        native={stores.engine.native}
        progress={control.progress}
        disabled={control.disabled}
        onplay={control.play}
        onstop={control.stop}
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
      {#if isSummaryScreen(screen)}
        <SavesLine onopen={() => (savesOpen = true)} />
        {#if onMac()}<LastGameLine />{/if}
      {/if}
      {#if isSummaryScreen(screen) && !installing}
        <RecommendedHint waits={run.active || stores.profileActive.current || recommend.busy} />
      {/if}
    </div>
  {/if}

  <SavesDrawer open={savesOpen} onclose={() => (savesOpen = false)} />
  <QuickSettings open={drawerOpen} onclose={() => (drawerOpen = false)} onsettings={allSettings} />
</div>

<style>
  .left-out {
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  /* Clear of the accents of the large letters under it. */
  .engine-badge:not(:empty) {
    margin-bottom: 18px;
  }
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
