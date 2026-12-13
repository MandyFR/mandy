<script lang="ts">
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'

  const { window: win } = useStores()

  let maximized = $state(false)

  // Read at the start and again after every resize: that is when a window gets maximised or restored.
  $effect(() => {
    let gone = false
    let off: (() => void) | undefined
    const read = () => {
      win.isMaximized().then(
        (value) => {
          if (!gone) maximized = value
        },
        () => {},
      )
    }
    read()
    win.onResized(read).then(
      (unlisten) => {
        if (gone) unlisten()
        else off = unlisten
      },
      () => {},
    )
    return () => {
      gone = true
      off?.()
    }
  })
</script>

<div class="wc">
  <button type="button" aria-label={t('window.minimize')} onclick={() => void win.minimize()}>
    <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1 5h8" /></svg>
  </button>
  <button
    type="button"
    aria-label={maximized ? t('window.restore') : t('window.maximize')}
    onclick={() => void win.toggleMaximize()}
  >
    <svg viewBox="0 0 10 10" aria-hidden="true">
      {#if maximized}
        <path d="M2.5 2.5V1h6.5v6.5H7.5" /><rect x="1" y="2.5" width="6.5" height="6.5" />
      {:else}
        <rect x="1" y="1" width="8" height="8" />
      {/if}
    </svg>
  </button>
  <button type="button" class="x" aria-label={t('window.close')} onclick={() => void win.close()}>
    <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1 1l8 8M9 1l-8 8" /></svg>
  </button>
</div>

<style>
  .wc {
    display: flex;
    align-self: flex-start;
  }
  button {
    width: var(--wc-w);
    height: var(--wc-h);
    display: grid;
    place-items: center;
    opacity: 0.75;
  }
  button:hover {
    opacity: 1;
    background: var(--wc-hover);
  }
  .x:hover {
    background: var(--close-hover);
  }
  svg {
    width: 10px;
    height: 10px;
    stroke: currentColor;
    fill: none;
    stroke-width: 1;
  }
</style>
