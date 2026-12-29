<script lang="ts">
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /** A Mac without Apple's D3DMetal: the way to Apple's page, and the file once the player has it. */
  const { metal } = useStores()
  const state = $derived(metal.state)
</script>

{#if state.kind === 'asked' || state.kind === 'waiting'}
  <div class="veil" data-testid="metal">
    <div
      class="card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="metal-title"
      aria-describedby="metal-body"
      use:modal={() => metal.close()}
    >
      <b id="metal-title">{t(state.kind === 'asked' ? 'start.metal.title' : 'start.metal.waiting_title')}</b>
      <p id="metal-body">{t(state.kind === 'asked' ? 'start.metal.ask' : 'start.metal.waiting')}</p>
      {#if state.kind === 'asked' && state.why}
        <p class="why" role="alert">{t('start.metal.why', { why: state.why })}</p>
      {/if}
      <div class="acts">
        <Button variant="ghost" small onclick={() => void metal.choose()}>{t('start.metal.choose')}</Button>
        <Button variant="primary" small onclick={() => void metal.get()}>
          {t(state.kind === 'asked' ? 'start.metal.get' : 'start.metal.again')}
        </Button>
      </div>
    </div>
  </div>
{:else if state.kind === 'putting' || state.kind === 'fetching'}
  <div class="veil" data-testid="metal">
    <div class="card" role="status">
      <b>{t(state.kind === 'putting' ? 'start.metal.putting' : 'start.metal.fetching')}</b>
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
  .card {
    width: 430px;
    max-height: calc(100% - 48px);
    overflow-y: auto;
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  b {
    display: block;
    margin-bottom: 3px;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    overflow-wrap: anywhere;
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .why {
    margin-top: 10px;
    color: var(--warn);
    overflow-wrap: anywhere;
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
