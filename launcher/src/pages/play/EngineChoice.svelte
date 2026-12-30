<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { NATIVE, USUAL } from '../../lib/state/engine.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'

  /** Over PLAY: which engine it starts. With the native one, how far it is (what its first start costs stands in the line below, `StatusLine`). */
  const { engine } = useStores()

  const options = $derived([
    { value: USUAL, label: t('settings.paths.engine.option.usual') },
    { value: NATIVE, label: t('settings.paths.engine.option.native') },
  ])
</script>

<div class="engine" data-testid="engine-choice">
  <span class="name" aria-hidden="true">{t('settings.paths.section.engine')}</span>
  <Segmented
    label={t('settings.paths.section.engine')}
    {options}
    value={engine.native ? NATIVE : USUAL}
    onchange={(value) => engine.choose(value)}
  />
  {#if engine.native}<p>
      {#if engine.picked}{t('native.picked')}{' '}{/if}{t('native.lacks')}
    </p>{/if}
</div>

<style>
  .engine {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 10px;
  }
  .name {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  p {
    flex-basis: 100%;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
</style>
