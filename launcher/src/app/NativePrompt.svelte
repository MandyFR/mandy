<script lang="ts">
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /** Before the native engine is turned on: what it is, what it lacks, what the first start costs, where the saves are. */
  const { engine } = useStores()

  const no = (): void => engine.answer(false)
</script>

<div class="veil" data-testid="native-prompt">
  <div
    class="card"
    role="dialog"
    aria-modal="true"
    aria-labelledby="native-title"
    aria-describedby="native-body"
    use:modal={no}
  >
    <b id="native-title">{t('native.ask.title')}</b>
    <div id="native-body">
      <p>{t('settings.paths.engine.hint')}</p>
      <dl>
        <dt>{t('native.ask.lacks.title')}</dt>
        <dd>{t('native.lacks')}</dd>
        <dt>{t('native.ask.cost.title')}</dt>
        <dd>{t('native.cost')}</dd>
        <dt>{t('native.ask.saves.title')}</dt>
        <dd>
          {t('native.ask.saves')}
          {#if engine.copies}<span class="path">{engine.copies}</span>{/if}
        </dd>
      </dl>
    </div>
    <div class="acts">
      <Button variant="ghost" small onclick={no}>{t('native.ask.no')}</Button>
      <Button variant="primary" small onclick={() => engine.answer(true)}>{t('native.ask.yes')}</Button>
    </div>
  </div>
</div>

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 10;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.35);
  }
  .card {
    width: min(460px, calc(100% - 40px));
    max-height: calc(100% - 40px);
    overflow: auto;
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
    overflow-wrap: anywhere;
  }
  b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin-bottom: 4px;
  }
  p,
  dd {
    margin: 0;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  dl {
    margin: 0;
  }
  dt {
    margin-top: 12px;
    font-size: var(--fs-control);
    font-weight: var(--fw-label);
  }
  .path {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-hint);
    color: var(--fg);
    user-select: text;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 16px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
