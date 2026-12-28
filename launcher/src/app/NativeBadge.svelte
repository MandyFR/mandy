<script lang="ts">
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'

  /** Says that the native engine is the one PLAY starts, where there is another: over the headline of PLAY, and on the bar of the other pages. */
  const { engine } = useStores()
</script>

{#if engine.marked}
  <span class="badge" data-testid="native-badge">
    <i aria-hidden="true"></i>{t('settings.paths.engine.option.native')}
  </span>
{/if}

<style>
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    width: fit-content;
    padding: 5px 12px 5px 10px;
    border-radius: 999px;
    border: 1px solid var(--native-line);
    background: var(--native-fill);
    color: var(--native-ink);
    font-size: var(--fs-control);
    font-weight: var(--fw-bold);
    white-space: nowrap;
  }
  i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--native-grad);
    box-shadow: 0 0 10px var(--native-a);
  }
</style>
