<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { getFieldDimState, settingValue, streamlineWanting } from '../../lib/settings/rules'
  import { messageOf } from '../../lib/util'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  const { runtimes, settings, hardware, commands, notices } = useStores()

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

  // DLSS frame generation on an RTX 40 or 50: the game takes NVIDIA Streamline for it by itself, if it is there.
  const streamlineMissing = $derived(
    runtimes.checked && streamlineWanting(settings.values, hardware.current, runtimes.packages),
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
</script>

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
  .acts {
    display: flex;
    gap: 8px;
  }
</style>
