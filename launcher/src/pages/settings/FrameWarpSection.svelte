<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { isRtxCard } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  /**
   * NVIDIA Reflex 2 Frame Warp: only its DLL (the `dlss-latewarp` runtime, which nothing else installs), downloaded or
   * removed here with a click, never by itself. Whether Frame Warp is on is settings.ini's `frame_warp`, changed in game
   * (F1, whose text for the missing DLL names this button).
   */
  const { hardware, runtimes, settings } = useStores()

  const ID = 'dlss-latewarp'
  const pkg = $derived(isRtxCard(hardware.current) ? runtimes.packages.find((p) => p.id === ID) : undefined)
  const blocked = $derived(runtimes.busy || !settings.config.paths.leonidaExe)

  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })
</script>

{#if pkg}
  <div data-testid="frame-warp-section">
    <h3>{t('settings.upscaling.section.frame_warp')}</h3>
    <div class="callout" role="note">
      <span>
        {#if pkg.status === 'Verified'}
          <b>{t('settings.upscaling.frameWarp.installed')}</b>
        {:else if pkg.status === 'Installed'}
          <b>{t('settings.upscaling.frameWarp.mismatched')}</b>
        {:else}
          <b>{t('settings.upscaling.frameWarp.missing')}</b>
        {/if}
        <span>{t('settings.upscaling.frameWarp.hint')}</span>
        <span>{t('settings.upscaling.frameWarp.source')}</span>
      </span>
      <span class="acts">
        {#if pkg.status !== 'Missing'}
          <Button variant="ghost" small disabled={blocked} onclick={() => void runtimes.remove(ID)}>
            {t('settings.upscaling.frameWarp.remove')}
          </Button>
        {/if}
        {#if pkg.status !== 'Verified'}
          <Button variant="primary" small disabled={blocked} onclick={() => void runtimes.install(ID)}>
            {t('settings.upscaling.frameWarp.download')}
          </Button>
        {/if}
      </span>
    </div>
  </div>
{/if}

<style>
  .callout {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 14px;
    margin: 6px 0;
    padding: 14px 16px;
    border-radius: var(--r-callout);
    background: var(--callout-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .callout b {
    display: block;
    color: var(--fg);
    font-weight: var(--fw-label);
  }
  .callout span span {
    display: block;
    margin-top: 2px;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
