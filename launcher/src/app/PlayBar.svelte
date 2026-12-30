<script lang="ts">
  import { tick } from 'svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { graphicsPreset } from '../lib/settings/profile'
  import { useStores } from '../lib/state/context'
  import { playControl } from '../lib/state/playControl'
  import { PROFILE_LABEL, presetLabel } from '../lib/state/upscalingLabel'
  import PlayButton from '../lib/ui/PlayButton.svelte'
  import { portal } from '../pages/play/portal'
  import RunNotice from '../pages/play/RunNotice.svelte'
  import NativeBadge from './NativeBadge.svelte'
  import StatusChip from './StatusChip.svelte'
  import { versionName } from '../lib/version'

  /**
   * PLAY at the foot of every page but PLAY itself, with the state of the game and what it starts with. The button is the
   * PLAY page's, from the same state (`playControl`): nothing is decided here.
   */
  const stores = useStores()
  const { run, settings, hardware } = stores
  const control = playControl(stores)

  const summary = $derived.by((): string => {
    const profile = settings.profile(hardware.current)
    const { launch } = settings.config
    return [
      t(profile ? PROFILE_LABEL[profile] : 'settings.profile.custom'),
      presetLabel(graphicsPreset(launch, settings.values)),
      launch.resolution === 'default' ? t('playbar.resolution.default') : launch.resolution.replace('x', ' × '),
      `v${versionName(stores.version)}`,
    ].join(' · ')
  })

  // A run that fails while the player is on one of these pages says why there. One that failed on PLAY said it there.
  const before = run.state
  const failedHere = $derived(run.state.kind === 'failed' && run.state !== before)

  let bar = $state<HTMLElement>()

  /** The notice took the focus with it: PLAY takes it. */
  async function focusPlay(): Promise<void> {
    await tick()
    if (document.activeElement && document.activeElement !== document.body) return
    bar?.querySelector<HTMLButtonElement>('button.play')?.focus()
  }
</script>

{#if failedHere}
  <div use:portal={'[data-notice-slot]'}>
    <RunNotice ondismissed={() => void focusPlay()} />
  </div>
{/if}

<section class="bar" aria-label={t('nav.play')} data-testid="play-bar" bind:this={bar}>
  <div class="now">
    <div class="state"><StatusChip /><NativeBadge /></div>
    <span class="sum tnum" data-testid="play-bar-summary">{control.installing ?? summary}</span>
  </div>
  <PlayButton
    compact
    native={stores.engine.native}
    screen={control.screen}
    progress={control.progress}
    disabled={control.disabled}
    onplay={control.play}
    onstop={control.stop}
  />
</section>

<style>
  .bar {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 6;
    height: var(--playbar-h);
    padding: 0 28px 0 var(--page-margin);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    background: var(--surface-playbar);
    border-top: 1px solid var(--line);
    view-transition-name: playbar;
  }
  .now {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .state {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  /* The state is the first thing read here: a little larger than in the top bar. */
  .now :global(.chip) {
    gap: 10px;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-bold);
  }
  .sum {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-control);
    color: var(--mute);
  }
</style>
