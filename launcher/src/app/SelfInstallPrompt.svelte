<script lang="ts">
  import { onMount } from 'svelte'
  import { formatBytes } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'

  /**
   * The first start's install, before anything else (the shortcuts question waits behind it): Mandy puts its program in
   * a `Mandy` folder of its own (`C:\Mandy` by default; a drive's quick choice, or another folder) so the updates and
   * shortcuts do not depend on the Downloads folder. Install is the default; there is no "stay here". The free space of
   * each fixed drive shows, and a warning under the program's needs (it does not block). Run from inside a zip, it says
   * to extract the zip first.
   */
  const { selfInstall, window: win } = useStores()

  let card = $state<HTMLElement>()

  const fraction = $derived.by(() => {
    const p = selfInstall.progress
    if (!p || !p.total) return null
    return Math.min(1, Math.max(0, p.bytes / p.total))
  })

  onMount(() => {
    card?.querySelector<HTMLButtonElement>('.btn.primary')?.focus()
  })
</script>

<div class="veil" data-testid="selfinstall-prompt">
  <div class="card" role="dialog" aria-modal="true" aria-labelledby="selfinstall-title" bind:this={card}>
    {#if selfInstall.status.state === 'extractZip'}
      <b id="selfinstall-title">{t('selfinstall.zip.title')}</b>
      <p>{t('selfinstall.zip.body')}</p>
      <div class="acts">
        <Button variant="primary" small onclick={() => void win.close()}>{t('selfinstall.zip.close')}</Button>
      </div>
    {:else}
      <b id="selfinstall-title">{t('selfinstall.title')}</b>
      <p>
        {selfInstall.replaces
          ? t('selfinstall.over', { dir: selfInstall.target, older: selfInstall.replaces })
          : t('selfinstall.body', { dir: selfInstall.target })}
      </p>
      {#if selfInstall.drives.length > 1}
        <div class="drives" role="group" aria-label={t('selfinstall.drives')}>
          {#each selfInstall.drives as drive (drive.root)}
            <button
              type="button"
              class="drive"
              aria-pressed={selfInstall.drive?.root === drive.root}
              disabled={selfInstall.installing}
              onclick={() => void selfInstall.chooseDrive(drive.root)}
            >
              <b>{drive.root.replace(/\\$/, '')}</b>
              <span>{t('selfinstall.free', { size: formatBytes(drive.freeBytes) })}</span>
            </button>
          {/each}
        </div>
      {:else if selfInstall.freeBytes !== null}
        <p class="note">{t('selfinstall.free', { size: formatBytes(selfInstall.freeBytes) })}</p>
      {/if}
      {#if selfInstall.lowSpace}
        <p class="warn" role="status">
          {t('selfinstall.low_space', { size: formatBytes(selfInstall.freeBytes ?? 0) })}
        </p>
      {/if}
      {#if selfInstall.status.mode === 'download'}
        <p class="note">{t('selfinstall.download')}</p>
      {/if}
      {#if selfInstall.fallback}
        <p class="warn" role="status">
          {t('selfinstall.fallback', { wanted: selfInstall.fallback.wanted, latest: selfInstall.fallback.latest })}
        </p>
      {/if}
      {#if selfInstall.installing}
        <p class="note" aria-live="polite">{selfInstall.progress?.message ?? t('selfinstall.installing')}</p>
        <div
          class="bar"
          role="progressbar"
          aria-label={t('selfinstall.installing')}
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={fraction === null ? undefined : Math.round(fraction * 100)}
        >
          <i style:transform="scaleX({fraction ?? 0})"></i>
        </div>
      {/if}
      {#if selfInstall.error}
        <p class="error" role="alert">{selfInstall.error}</p>
      {/if}
      <div class="acts">
        {#if selfInstall.canLater}
          <Button variant="ghost" small disabled={selfInstall.installing} onclick={() => selfInstall.later()}>
            {t('selfinstall.later')}
          </Button>
        {/if}
        <Button variant="ghost" small disabled={selfInstall.installing} onclick={() => void selfInstall.choose()}>
          {t('selfinstall.choose')}
        </Button>
        <Button variant="primary" small disabled={selfInstall.installing} onclick={() => void selfInstall.install()}>
          {t('selfinstall.install')}
        </Button>
      </div>
    {/if}
  </div>
</div>

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 11;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.35);
  }
  .card {
    width: var(--update-card-w);
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin-bottom: 3px;
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  .note {
    margin-top: 8px;
  }
  .error,
  .warn {
    margin-top: 8px;
    color: var(--fg);
  }
  .drives {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
  }
  .drive {
    display: grid;
    gap: 1px;
    min-width: 92px;
    padding: 6px 10px;
    border: 1px solid rgb(255 255 255 / 0.12);
    border-radius: var(--r-update);
    background: transparent;
    color: var(--mute);
    font: inherit;
    font-size: var(--fs-control);
    text-align: left;
    cursor: pointer;
  }
  .drive b {
    margin: 0;
    font-size: var(--fs-control);
    color: var(--fg);
  }
  .drive[aria-pressed='true'] {
    border-color: var(--fg);
  }
  .drive:disabled {
    cursor: default;
    opacity: 0.6;
  }
  .bar {
    height: 4px;
    border-radius: var(--r-bar);
    background: var(--update-track);
    overflow: hidden;
    margin-top: 10px;
  }
  .bar i {
    display: block;
    height: 100%;
    width: 100%;
    background: var(--grad);
    transform-origin: 0 50%;
    transition: transform var(--dur-update-fade) linear;
  }
  .acts {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 14px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
