<script lang="ts">
  import { formatBytes } from '../lib/i18n/format'
  import { t, tn } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /** A Mac short of memory before PLAY: who holds much of it, for the player to pick from. */
  const { hungry } = useStores()
  const state = $derived(hungry.state)
  const picked = $derived(hungry.picked)
</script>

{#if state.kind === 'asked'}
  <div class="veil" data-testid="hungry">
    <div
      class="card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="hungry-title"
      aria-describedby="hungry-body"
      use:modal={() => hungry.close()}
    >
      <b id="hungry-title">{t('start.apps.title')}</b>
      <p id="hungry-body">
        {t('start.apps.body', { free: formatBytes(state.hungry.free), wants: formatBytes(state.hungry.wants) })}
      </p>
      <ul>
        {#each state.hungry.apps as app (app.pid)}
          <li>
            <label>
              <input type="checkbox" checked={hungry.isPicked(app.pid)} onchange={() => hungry.toggle(app.pid)} />
              <span class="name">{app.name}</span>
              <span class="size">{formatBytes(app.bytes)}</span>
            </label>
          </li>
        {/each}
      </ul>
      <p class="hint">{t('start.apps.polite')}</p>
      <div class="acts">
        <Button variant="ghost" small onclick={() => hungry.play()}>{t('start.apps.play')}</Button>
        <Button variant="primary" small disabled={picked.count === 0} onclick={() => void hungry.quit()}>
          {picked.count === 0
            ? t('start.apps.pick')
            : tn('start.apps.quit', picked.count, { size: formatBytes(picked.bytes) })}
        </Button>
      </div>
    </div>
  </div>
{:else if state.kind === 'closing'}
  <div class="veil" data-testid="hungry">
    <div class="card" role="status"><b>{t('start.apps.closing')}</b></div>
  </div>
{:else if state.kind === 'left'}
  <div class="veil" data-testid="hungry">
    <div
      class="card"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="hungry-title"
      aria-describedby="hungry-body"
      use:modal={() => hungry.close()}
    >
      <b id="hungry-title">{t('start.apps.left', { names: state.names.join(', ') })}</b>
      <p id="hungry-body">{t('start.apps.left_body')}</p>
      <div class="acts">
        <Button variant="ghost" small onclick={() => hungry.close()}>{t('mods.ask.no')}</Button>
        <Button variant="primary" small onclick={() => hungry.play()}>{t('start.anyway')}</Button>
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
    overflow-wrap: anywhere;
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
    font-size: var(--fs-control);
  }
  li + li {
    border-top: 1px solid var(--row-line);
  }
  label {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
    cursor: pointer;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .size {
    flex: none;
    color: var(--mute);
    font-variant-numeric: tabular-nums;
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
