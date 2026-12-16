<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import {
    NEURAL_RENDERING,
    dlssNrWithFrameGeneration,
    isRtx20to40,
    isRtx50,
    neuralRenderingOn,
  } from '../../lib/settings/rules'
  import { messageOf } from '../../lib/util'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import { useTouch } from './saveContext'

  /**
   * DLSS 5 (Neural Rendering): offered on the cards the game runs it on (`isRtx50`, `isRtx20to40`), off by default. The switch is settings.ini's
   * `neural_rendering`, the key the game's F1 menu writes too: it shows what the file says at each read (Settings opened,
   * a game ended) and writes `on` or `off` there. PLAY never passes LEONIDA_DLSS_NR (it would lock F1), only the folder
   * of NVIDIA's nvngx_dlssnr.dll (the `dlss-nr` runtime) once installed, which the player downloads here with a click,
   * from NVIDIA's RTX Remix release; never by itself. No strength choice: the game's own defaults stay.
   *
   * On a GeForce RTX 20, 30 or 40 the same switch, with the `dlss-nr-compat` runtime instead: a build of the DLL that
   * NVIDIA did not sign, made by a third party, experimental, which the game loads itself from its own folder after
   * checking its SHA-256. Downloaded here with a click too, never by itself.
   */
  const { hardware, runtimes, settings, commands, notices } = useStores()
  const touch = useTouch()

  const rtx50 = $derived(isRtx50(hardware.current))
  const compat = $derived(!rtx50 && isRtx20to40(hardware.current))
  const shown = $derived(rtx50 || compat)
  const on = $derived(neuralRenderingOn(settings.values))
  const pkgId = $derived(compat ? 'dlss-nr-compat' : 'dlss-nr')
  const pkg = $derived(runtimes.packages.find((p) => p.id === pkgId))
  const withFrameGeneration = $derived(dlssNrWithFrameGeneration(settings.values))

  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })

  function setOn(value: boolean): void {
    settings.setValue(NEURAL_RENDERING, value ? 'on' : 'off')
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
    <div class="row" class:mod={on} data-row="dlssNr">
      <div class="l">
        <b>{t('settings.upscaling.dlssNr.label')}</b>
        <span>{compat ? t('settings.upscaling.dlssNr.compat_hint') : t('settings.upscaling.dlssNr.hint')}</span>
        <span>{t('settings.upscaling.dlssNr.in_game')}</span>
      </div>
      <div class="ctl">
        <Switch label={t('settings.upscaling.dlssNr.label')} checked={on} onchange={setOn} />
      </div>
    </div>
    {#if withFrameGeneration}
      <p class="warn" role="note" data-testid="dlss-nr-fg-warning">{t('settings.upscaling.dlssNr.fg_warning')}</p>
    {/if}
    {#if pkg}
      <div class="callout" role="note" data-testid={compat ? 'dlss-nr-compat-callout' : 'dlss-nr-callout'}>
        <span>
          {#if compat}
            {#if pkg.status === 'Verified'}
              <b>{t('settings.upscaling.dlssNr.compat_installed')}</b>
            {:else if pkg.status === 'Installed'}
              <b>{t('settings.upscaling.dlssNr.compat_mismatched')}</b>
            {:else}
              <b>{on ? t('settings.upscaling.dlssNr.compat_needed') : t('settings.upscaling.dlssNr.compat_missing')}</b>
            {/if}
            <span>{t('settings.upscaling.dlssNr.compat_source')}</span>
            {#if pkg.status !== 'Verified'}
              <span>{t('settings.upscaling.dlssNr.compat_size')}</span>
            {/if}
          {:else}
            {#if pkg.status === 'Verified'}
              <b>{t('settings.upscaling.dlssNr.installed')}</b>
            {:else if pkg.status === 'Installed'}
              <b>{t('settings.upscaling.dlssNr.mismatched')}</b>
            {:else}
              <b>{on ? t('settings.upscaling.dlssNr.needed') : t('settings.upscaling.dlssNr.missing')}</b>
            {/if}
            <span>{t('settings.upscaling.dlssNr.source')}</span>
            {#if pkg.status !== 'Verified'}
              <span>{t('settings.upscaling.dlssNr.size')}</span>
            {/if}
          {/if}
        </span>
        <span class="acts">
          {#if !compat}
            <Button variant="ghost" small onclick={() => void openSource()}>
              {t('settings.upscaling.dlssNr.source_link')}
            </Button>
          {/if}
          {#if pkg.status !== 'Missing'}
            <Button
              variant="ghost"
              small
              disabled={runtimes.busy || !settings.config.paths.leonidaExe}
              onclick={() => void runtimes.remove(pkgId)}
            >
              {t('settings.upscaling.dlssNr.remove')}
            </Button>
          {/if}
          {#if pkg.status !== 'Verified'}
            <Button
              variant="primary"
              small
              disabled={runtimes.busy || !settings.config.paths.leonidaExe}
              onclick={() => void runtimes.install(pkgId)}
            >
              {compat ? t('settings.upscaling.dlssNr.compat_download') : t('settings.upscaling.dlssNr.download')}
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
