<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { getFieldDimState, isNvidiaOrUnknown, isRtx20or30 } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import { useTouch } from './saveContext'

  const { hardware, runtimes, settings } = useStores()
  const touch = useTouch()

  const gpu = $derived(hardware.current?.gpu ?? null)
  // A card whose name is not known yet is taken for NVIDIA (`isNvidiaOrUnknown`).
  const nvidia = $derived(isNvidiaOrUnknown(hardware.current))

  // The legacy "runtime callout": a setting that needs a package which is not installed says so, with the way to get it.
  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })
  const int8Missing = $derived(
    runtimes.checked &&
      settings.config.launch.dlssInt8 !== 'off' &&
      !getFieldDimState('dlssInt8', settings.values).disabled &&
      runtimes.packages.some((pkg) => pkg.id === 'dlss-int8' && pkg.status === 'Missing'),
  )

  /** The legacy `applyBestPreset`: DLSS and DLSS frame generation with Reflex on NVIDIA, FSR and FSR frame generation elsewhere. */
  function apply(): void {
    if (nvidia) {
      // The MFG Unlocker only where it helps: an RTX 20 or 30.
      settings.setLaunch('useMfgUnlocker', isRtx20or30(hardware.current))
      settings.setValue('upscaler', 'dlss')
      settings.setValue('upscaler_mode', 'quality')
      settings.setValue('frame_generation', '2x')
      settings.setValue('frame_generator', 'dlss')
      settings.setValue('reflex', 'on')
    } else {
      settings.setValue('upscaler', 'fsr')
      settings.setValue('upscaler_mode', 'quality')
      settings.setValue('frame_generation', '2x')
      settings.setValue('frame_generator', 'fsr')
    }
    touch()
  }
</script>

<div class="callout" role="note">
  <span>
    <b>{t('settings.upscaling.callout.lead', { gpu: gpu ?? t('settings.upscaling.callout.this_pc') })}</b>
    <span>{nvidia ? t('settings.upscaling.callout.body') : t('settings.upscaling.callout.body_fsr')}</span>
  </span>
  <span class="acts">
    <Button variant="primary" small onclick={apply}>{t('settings.apply')}</Button>
  </span>
</div>

{#if int8Missing}
  {@const name = t('settings.upscaling.runtime.int8')}
  <div class="callout" role="note">
    <span>{t('settings.upscaling.runtime.body', { name })}</span>
    <span class="acts">
      <Button
        variant="primary"
        small
        disabled={runtimes.busy || !settings.config.paths.leonidaExe}
        onclick={() => void runtimes.install('dlss-int8')}
      >
        {t('settings.upscaling.runtime.install', { name })}
      </Button>
    </span>
  </div>
{/if}

<style>
  .callout {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 14px;
    margin: 12px 0 6px;
    padding: 14px 16px;
    border-radius: var(--r-callout);
    background: var(--callout-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-control);
    color: var(--mute);
  }
  b {
    color: var(--fg);
    font-weight: var(--fw-label);
  }
  .acts {
    display: flex;
    gap: 8px;
  }
</style>
