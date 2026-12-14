<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import {
    applyRecommended,
    isRecommendedApplied,
    recommendedLine,
    recommendedSetup,
  } from '../../lib/state/recommended'
  import Button from '../../lib/ui/Button.svelte'
  import { useTouch } from './saveContext'

  const { hardware, settings } = useStores()
  const touch = useTouch()

  const reco = $derived(recommendedSetup(hardware.current))
  const applied = $derived(isRecommendedApplied(reco, settings.config, settings.values))
  const card = $derived(
    reco
      ? [reco.gpu, reco.vramGb !== null ? `${reco.vramGb} ${t('settings.unit.gb')}` : null].filter(Boolean).join(' · ')
      : '',
  )

  let busy = $state(false)

  /** Everything the advice covers, at once: the console profile, the textures when lowered, the upscaling setup. */
  async function apply(): Promise<void> {
    busy = true
    touch()
    try {
      await applyRecommended(settings, reco)
    } finally {
      busy = false
    }
  }
</script>

{#if reco}
  <div class="reco" role="note" data-testid="recommended-block">
    <span class="txt">
      <span class="top">
        <b>{t('settings.reco.title')}</b>
        {#if card}<span class="card" title={card}>{card}</span>{/if}
      </span>
      <span class="line">{recommendedLine(reco)}</span>
    </span>
    {#if applied}
      <span class="done">
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 6.5l2.5 2.5L10 3" /></svg>{t('settings.reco.applied')}
      </span>
    {:else}
      <Button variant="primary" small disabled={busy} onclick={() => void apply()}>{t('settings.apply')}</Button>
    {/if}
  </div>
{/if}

<style>
  .reco {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 14px;
    margin: 0 0 4px;
    padding: 12px 16px;
    border-radius: var(--r-callout);
    background: var(--callout-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .txt {
    display: grid;
    gap: 3px;
    min-width: 0;
  }
  .top {
    display: flex;
    align-items: baseline;
    gap: 10px;
    min-width: 0;
  }
  b {
    flex: none;
    color: var(--fg);
    font-weight: var(--fw-label);
  }
  .card {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-hint);
  }
  .line {
    color: var(--fg);
    font-weight: var(--fw-semi);
  }
  .done {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
    color: var(--ok);
    font-weight: var(--fw-label);
  }
  .done svg {
    width: 12px;
    height: 12px;
    stroke: currentColor;
    stroke-width: 2;
    fill: none;
  }
</style>
