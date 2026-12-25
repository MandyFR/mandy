<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'

  /** `found`: the answer to a search, under its own heading; else the line that stays beside the tabs. */
  let { found = false }: { found?: boolean } = $props()
</script>

<!-- The keys are set in the game's own menu, not here: a player who looks for them is told where they are. -->
{#if found}
  <div class="sec">
    <h3>{t('settings.controls.title')}</h3>
    <p class="found">{t('settings.controls.where')}</p>
  </div>
{:else}
  <p class="aside" data-testid="controls-hint">{t('settings.controls.where')}</p>
{/if}

<style>
  .aside {
    margin: 14px 0 0;
    padding: 12px 4px 0 14px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  .found {
    margin: 4px 14px 10px;
    font-size: var(--fs-row);
    line-height: 1.45;
    color: var(--fg);
  }
</style>
