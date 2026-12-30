<script lang="ts">
  import { formatCount } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'
  import { onLinux } from '../lib/util'
  import { versionName } from '../lib/version'

  /**
   * A Mandy zip the player gave: held over the window, looked at, then what it is, plainly, before anything is
   * installed. One that is not the official file of its version cannot be installed.
   */
  const { givenZip } = useStores()

  const ORIGIN = {
    official: 'zip.origin.official',
    unknown: 'zip.origin.unknown',
    another: 'zip.origin.another',
  } as const

  const state = $derived(givenZip.state)
  const mb = (bytes: number) => formatCount(Math.max(1, Math.round(bytes / 1024 / 1024)))
  const zip = $derived(state.kind === 'asked' || state.kind === 'installing' ? state.zip : null)
  /** Something to think about first: the button does not say a plain "install". */
  const doubt = $derived(zip !== null && (zip.origin !== 'official' || zip.older))
  const same = $derived(zip !== null && zip.version === zip.currentVersion)
</script>

{#if state.kind === 'over'}
  <div class="veil drop" data-testid="zip-drop"><b>{t('zip.drop')}</b></div>
{:else if state.kind === 'fetching'}
  <div class="veil" data-testid="given-zip">
    <div class="card" role="status">
      <b>{t('zip.fetching', { version: versionName(state.version) })}</b>
      {#if state.total}
        <p>{t('update.downloading', { done: mb(state.bytes), size: mb(state.total) })}</p>
      {/if}
      <p>{t('zip.fetching_body')}</p>
    </div>
  </div>
{:else if state.kind === 'looking'}
  <div class="veil" data-testid="given-zip">
    <div class="card" role="status">
      <b>{t('zip.looking')}</b>
      <p>{t('zip.looking_body')}</p>
    </div>
  </div>
{:else if zip}
  <div class="veil" data-testid="given-zip">
    <div
      class="card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="zip-title"
      aria-describedby="zip-body"
      use:modal={() => givenZip.close()}
    >
      <b id="zip-title">{t('update.title', { version: versionName(zip.version) })}</b>
      <div id="zip-body">
        <p>{t(ORIGIN[zip.origin], { version: versionName(zip.version) })}</p>
        {#if zip.older && zip.origin !== 'another'}<p>
            {t('zip.older', { current: versionName(zip.currentVersion) })}
          </p>{/if}
        {#if same && zip.origin !== 'another'}<p>{t('zip.same')}</p>{/if}
      </div>
      {#if state.kind === 'installing'}
        <p role="status">{t('update.installing')}</p>
      {:else if zip.origin === 'another'}
        <div class="acts">
          <Button variant="primary" small onclick={() => givenZip.close()}>{t('zip.close')}</Button>
        </div>
      {:else}
        <div class="acts">
          <!-- With a doubt, what Enter presses is "Cancel". -->
          <Button variant={doubt ? 'primary' : 'ghost'} small onclick={() => givenZip.close()}>
            {t('zip.cancel')}
          </Button>
          <Button variant={doubt ? 'ghost' : 'primary'} small onclick={() => void givenZip.install()}>
            {t(doubt ? 'zip.install_anyway' : onLinux() ? 'zip.install_on' : 'zip.install')}
          </Button>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 11;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.35);
  }
  .drop {
    background: rgb(0 0 0 / 0.7);
    font-size: var(--fs-card-title);
    pointer-events: none;
  }
  .card {
    width: var(--update-card-w);
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .card b {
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
  p + p {
    margin-top: 8px;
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
