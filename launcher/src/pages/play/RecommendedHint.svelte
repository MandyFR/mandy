<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { applyRecommended, isRecommendedApplied, recommendedSetup } from '../../lib/state/recommended'
  import Lnk from './Lnk.svelte'

  /** Shown under the summary line: whether the next start uses the advice of Settings, and a way to it if not. */
  let { waits = false }: { waits?: boolean } = $props()

  const { hardware, settings } = useStores()

  const reco = $derived(recommendedSetup(hardware.current))
  const applied = $derived(isRecommendedApplied(reco, settings.config, settings.values))
  let busy = $state(false)

  /** The advised profile and what goes beside it, at once; the line then turns to its ✓. */
  async function apply(): Promise<void> {
    busy = true
    try {
      await applyRecommended(settings, reco, hardware.current)
    } finally {
      busy = false
    }
  }
</script>

{#if reco}
  <div class="hint" data-testid="recommended-hint">
    {#if applied}
      <span class="ok">{t('play.reco.applied')}</span>
    {:else}
      <Lnk disabled={busy || waits} onclick={() => void apply()}>{t('play.reco.apply')}</Lnk>
    {/if}
  </div>
{/if}

<style>
  .hint {
    margin-top: -4px;
    min-height: 16px;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .ok {
    color: var(--ok);
  }
</style>
