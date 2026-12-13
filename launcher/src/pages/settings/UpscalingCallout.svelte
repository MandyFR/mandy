<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { getFieldDimState, isNvidiaOrUnknown, settingValue } from '../../lib/settings/rules'
  import { messageOf } from '../../lib/util'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import { useTouch } from './saveContext'

  const { hardware, runtimes, settings, commands, notices } = useStores()
  const touch = useTouch()

  const gpu = $derived(hardware.current?.gpu ?? null)
  // As the legacy `isNvidiaGpu`: an NVIDIA card by its name. A card whose name is not known yet gets the FSR setup.
  const nvidia = $derived(gpu !== null && gpu !== '' && isNvidiaOrUnknown(hardware.current))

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

  async function openLicence(name: string): Promise<void> {
    try {
      await commands.openLink(name)
    } catch (error) {
      notices.push({ tone: 'error', title: t('settings.upscaling.runtime.licence_failed'), body: messageOf(error) })
    }
  }

  /**
   * The legacy `applyBestPreset`, on a click only: DLSS Quality, DLSS frame generation 2× and Reflex on NVIDIA; FSR
   * Quality and FSR frame generation 2× elsewhere. The MFG Unlocker stays as the player set it (its own row in Settings):
   * it serves RTX 20 and 30 cards only, and turning it off later must not take the frame generation with it.
   */
  function apply(): void {
    if (nvidia) {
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

{#if xessNeeded}
  {@const name = t('settings.upscaling.runtime.xess')}
  <div class="callout" role="note" data-testid="xess-callout">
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
        onclick={() => void runtimes.install('xess')}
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
