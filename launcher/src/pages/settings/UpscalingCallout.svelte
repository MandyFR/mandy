<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import {
    RAY_RECONSTRUCTION_PACKAGE,
    XESS_UPSCALER_PACKAGE,
    rayReconstructionWanting,
    settingValue,
    streamlineWanting,
    xessUpscalerWanting,
  } from '../../lib/settings/rules'
  import { messageOf } from '../../lib/util'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  const { runtimes, settings, hardware, commands, notices } = useStores()

  // The legacy "runtime callout": a setting that needs a package which is not installed says so, with the way to get it.
  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })
  // DLSS frame generation on an RTX 40 or 50: the game takes NVIDIA Streamline for it by itself, if it is there.
  const streamlineMissing = $derived(
    runtimes.checked && streamlineWanting(settings.values, hardware.current, runtimes.packages),
  )

  // DLSS Ray Reconstruction on, and its DLL not there (its install at the start failed).
  const rayReconstructionMissing = $derived(
    runtimes.checked && rayReconstructionWanting(settings.values, hardware.current, runtimes.packages),
  )

  // XeFG (Intel XeSS frame generation) needs Intel's DLLs, which nothing installs by itself: picked with frame
  // generation on and not there (or with other files), the way to get them, from Intel's release, with Intel's licence.
  const xess = $derived(runtimes.packages.find((pkg) => pkg.id === 'xess'))
  const xessNeeded = $derived(
    runtimes.checked &&
      !!xess &&
      xess.status !== 'Verified' &&
      settingValue(settings.values, 'frame_generator') === 'xefg' &&
      !['default', 'off'].includes(settingValue(settings.values, 'frame_generation')),
  )

  // The upscaler XeSS: Intel's file, from the same release and with the same licence.
  const xessUpscalerMissing = $derived(runtimes.checked && xessUpscalerWanting(settings.values, runtimes.packages))

  /** What is missing of Intel's: the package to install, and its name. */
  const intel = $derived([
    ...(xessUpscalerMissing
      ? [{ id: XESS_UPSCALER_PACKAGE, name: t('settings.upscaling.runtime.xess_upscaler'), test: 'xess-sr-callout' }]
      : []),
    ...(xessNeeded ? [{ id: 'xess', name: t('settings.upscaling.runtime.xess'), test: 'xess-callout' }] : []),
  ])

  async function openLicence(name: string): Promise<void> {
    try {
      await commands.openLink(name)
    } catch (error) {
      notices.push({ tone: 'error', title: t('settings.upscaling.runtime.licence_failed'), body: messageOf(error) })
    }
  }
</script>

{#if streamlineMissing}
  <div class="callout" role="note" data-testid="streamline-callout">
    <span>{t('settings.upscaling.streamline.missing')}</span>
    <span class="acts">
      <Button
        variant="primary"
        small
        disabled={runtimes.busy || !settings.config.paths.leonidaExe}
        onclick={() => void runtimes.install('streamline')}
      >
        {t('settings.upscaling.runtime.install', { name: 'NVIDIA Streamline' })}
      </Button>
    </span>
  </div>
{/if}

{#if rayReconstructionMissing}
  {@const name = 'NVIDIA DLSS Ray Reconstruction'}
  <div class="callout" role="note" data-testid="dlss-rr-callout">
    <span>{t('settings.upscaling.runtime.body', { name })}</span>
    <span class="acts">
      <Button
        variant="primary"
        small
        disabled={runtimes.busy || !settings.config.paths.leonidaExe}
        onclick={() => void runtimes.install(RAY_RECONSTRUCTION_PACKAGE)}
      >
        {t('settings.upscaling.runtime.install', { name })}
      </Button>
    </span>
  </div>
{/if}

{#each intel as { id, name, test } (id)}
  <div class="callout" role="note" data-testid={test}>
    <span>
      {t('settings.upscaling.runtime.body', { name })}
      {t('settings.upscaling.runtime.xess_source')}
    </span>
    <span class="acts">
      <Button variant="ghost" small onclick={() => void openLicence(xess?.license ?? 'xess-license')}>
        {t('settings.upscaling.runtime.licence')}
      </Button>
      <Button
        variant="primary"
        small
        disabled={runtimes.busy || !settings.config.paths.leonidaExe}
        onclick={() => void runtimes.install(id)}
      >
        {t('settings.upscaling.runtime.install', { name })}
      </Button>
    </span>
  </div>
{/each}

<style>
  .callout {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 8px 14px 10px;
    padding: 12px 14px;
    border-radius: var(--r-callout);
    background: var(--callout-bg);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  .acts {
    display: flex;
    gap: 8px;
  }
</style>
