<script lang="ts">
  import { formatCount } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'
  import { RAY_TRACING } from '../lib/settings/profiles'
  import { useStores } from '../lib/state/context'
  import { advisedLabel } from '../lib/state/recommended'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /** A Mac with 16 or 18 GB before PLAY: what to change so that the game does not stand still when the city loads. */
  const { hardware, smallMac } = useStores()
  const state = $derived(smallMac.state)
  const size = $derived(formatCount(Math.round((hardware.current?.memoryBytes ?? 0) / 2 ** 30)))
</script>

{#if state.kind === 'asked'}
  <div class="veil" data-testid="small-mac">
    <div
      class="card"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="small-mac-title"
      aria-describedby="small-mac-body"
      use:modal={() => smallMac.close()}
    >
      <b id="small-mac-title">{t('start.small.title', { size })}</b>
      <p id="small-mac-body">{t('start.small.body')}</p>
      <ul>
        {#each state.items as item (item.key)}
          {@const rays = item.key === RAY_TRACING}
          <li>
            <strong>
              {t(rays ? 'settings.graphics.rayTracing.label' : 'settings.graphics.resolution.label')} → {advisedLabel(
                item.key,
                item.value,
              )}
            </strong>
            <span class="why">{t(rays ? 'start.small.rays' : 'start.small.picture')}</span>
          </li>
        {/each}
      </ul>
      <p class="hint">{t('start.small.hint')}</p>
      <div class="acts">
        <Button variant="ghost" small onclick={() => smallMac.keep()}>{t('start.small.keep')}</Button>
        <Button variant="primary" small onclick={() => smallMac.change()}>{t('start.small.change')}</Button>
      </div>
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
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  ul {
    margin: 12px 0 0;
    padding: 0 10px;
    border-radius: var(--r-callout);
    background: var(--ui-field);
  }
  li {
    list-style: none;
    padding: 8px 0;
    font-size: var(--fs-control);
  }
  li + li {
    border-top: 1px solid var(--row-line);
  }
  strong {
    display: block;
    font-weight: var(--fw-label);
  }
  .why {
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .hint {
    margin-top: 8px;
    font-size: var(--fs-hint);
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
