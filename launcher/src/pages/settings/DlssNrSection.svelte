<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { dlssNrWithFrameGeneration, isRtx50 } from '../../lib/settings/rules'
  import { messageOf } from '../../lib/util'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import { useTouch } from './saveContext'

  /**
   * DLSS 5 (Neural Rendering): offered on a GeForce RTX 50 only, off by default. On, PLAY passes LEONIDA_DLSS_NR=1 and the
   * folder of NVIDIA's nvngx_dlssnr.dll (the `dlss-nr` runtime), which the player downloads here with a click, from
   * NVIDIA's RTX Remix release; never by itself.
   */
  const { hardware, runtimes, settings, commands, notices } = useStores()
  const touch = useTouch()

  const shown = $derived(isRtx50(hardware.current))
  const launch = $derived(settings.config.launch)
  const pkg = $derived(runtimes.packages.find((p) => p.id === 'dlss-nr'))
  const withFrameGeneration = $derived(dlssNrWithFrameGeneration(launch, settings.values))

  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })

  function setOn(on: boolean): void {
    settings.setLaunch('dlssNr', on)
    touch()
  }

  function setStrength(value: string): void {
    settings.setLaunch('dlssNrStrength', value)
    touch()
  }

  async function openSource(): Promise<void> {
    try {
      await commands.openLink('dlssnr-source')
    } catch (error) {
      notices.push({ tone: 'error', title: t('settings.upscaling.dlssNr.source_failed'), body: messageOf(error) })
    }
  }
</script>

{#if shown}
  <div data-testid="dlss-nr-section">
    <h3>{t('settings.upscaling.section.dlss_nr')}</h3>
    <div class="row" class:mod={launch.dlssNr} data-row="dlssNr">
      <div class="l">
        <b>{t('settings.upscaling.dlssNr.label')}</b>
        <span>{t('settings.upscaling.dlssNr.hint')}</span>
      </div>
      <div class="ctl">
        <Switch label={t('settings.upscaling.dlssNr.label')} checked={launch.dlssNr} onchange={setOn} />
      </div>
    </div>
    <div
      class="row"
      class:mod={launch.dlssNrStrength !== 'default'}
      class:dim={!launch.dlssNr}
      data-row="dlssNrStrength"
      data-dimmed={launch.dlssNr ? undefined : 'true'}
    >
      <div class="l">
        <b>{t('settings.upscaling.dlssNrStrength.label')}</b>
        <span>
          {launch.dlssNr ? t('settings.upscaling.dlssNrStrength.hint') : t('settings.upscaling.dlssNrStrength.off')}
        </span>
      </div>
      <div class="ctl" inert={!launch.dlssNr}>
        <Segmented
          label={t('settings.upscaling.dlssNrStrength.label')}
          options={[
            { value: 'default', label: t('settings.upscaling.dlssNrStrength.option.default') },
            { value: 'strong', label: t('settings.upscaling.dlssNrStrength.option.strong') },
          ]}
          value={launch.dlssNrStrength}
          onchange={setStrength}
        />
      </div>
    </div>
    {#if withFrameGeneration}
      <p class="warn" role="note" data-testid="dlss-nr-fg-warning">{t('settings.upscaling.dlssNr.fg_warning')}</p>
    {/if}
    {#if pkg}
      <div class="callout" role="note" data-testid="dlss-nr-callout">
        <span>
          {#if pkg.status === 'Verified'}
            <b>{t('settings.upscaling.dlssNr.installed')}</b>
          {:else if pkg.status === 'Installed'}
            <b>{t('settings.upscaling.dlssNr.mismatched')}</b>
          {:else}
            <b>{launch.dlssNr ? t('settings.upscaling.dlssNr.needed') : t('settings.upscaling.dlssNr.missing')}</b>
          {/if}
          <span>{t('settings.upscaling.dlssNr.source')}</span>
          {#if pkg.status !== 'Verified'}
            <span>{t('settings.upscaling.dlssNr.size')}</span>
          {/if}
        </span>
        <span class="acts">
          <Button variant="ghost" small onclick={() => void openSource()}>
            {t('settings.upscaling.dlssNr.source_link')}
          </Button>
          {#if pkg.status !== 'Missing'}
            <Button
              variant="ghost"
              small
              disabled={runtimes.busy || !settings.config.paths.leonidaExe}
              onclick={() => void runtimes.remove('dlss-nr')}
            >
              {t('settings.upscaling.dlssNr.remove')}
            </Button>
          {/if}
          {#if pkg.status !== 'Verified'}
            <Button
              variant="primary"
              small
              disabled={runtimes.busy || !settings.config.paths.leonidaExe}
              onclick={() => void runtimes.install('dlss-nr')}
            >
              {t('settings.upscaling.dlssNr.download')}
            </Button>
          {/if}
        </span>
      </div>
    {/if}
  </div>
{/if}

<style>
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 18px;
    min-height: var(--row-min-h);
    border-top: 1px solid var(--line);
    padding: 8px 0;
  }
  .l {
    min-width: 0;
  }
  .l b {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .l span {
    display: block;
    font-size: var(--fs-hint);
    color: var(--mute);
    margin-top: 1px;
  }
  .row.mod .l b::after {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: var(--r-round);
    background: var(--pink);
  }
  .row.dim .l,
  .row.dim .ctl {
    opacity: var(--dim-opacity);
    pointer-events: none;
  }
  .warn {
    margin: 6px 0;
    font-size: var(--fs-hint);
    color: var(--fg);
  }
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
