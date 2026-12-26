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
  import type { Help } from './help.svelte'
  import Row from './Row.svelte'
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
  const { hardware, runtimes, settings, commands, notices, engine } = useStores()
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

  const help = (): Help => ({
    title: t('settings.upscaling.dlssNr.label'),
    text: [
      compat ? t('settings.upscaling.dlssNr.compat_hint') : t('settings.upscaling.dlssNr.hint'),
      t('settings.upscaling.dlssNr.in_game'),
    ].join(' '),
    facts: [],
    byDefault: t('settings.off'),
    reset: on ? () => setOn(false) : null,
  })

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
    <Row
      id="dlssNr"
      label={t('settings.upscaling.dlssNr.label')}
      {help}
      note={engine.native ? t('native.row.none') : ''}
      changed={on}
    >
      <Switch label={t('settings.upscaling.dlssNr.label')} checked={on} onchange={setOn} />
    </Row>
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
  .warn {
    margin: 6px 14px;
    font-size: var(--fs-hint);
    color: var(--warn);
  }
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
