<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import type { SettingsTabId } from '../../lib/settings/layout'
  import { SETTINGS_TABS } from './tabs'

  let {
    tab,
    counts,
    onselect,
  }: { tab: SettingsTabId; counts: Record<SettingsTabId, number>; onselect: (tab: SettingsTabId) => void } = $props()
</script>

<nav aria-label={t('settings.nav.label')}>
  {#each SETTINGS_TABS as item (item.id)}
    <button
      type="button"
      aria-current={tab === item.id ? 'page' : undefined}
      title={t(item.label)}
      onclick={() => onselect(item.id)}
    >
      <span class="l">{t(item.short ?? item.label)}</span>
      {#if counts[item.id] > 0}
        <span class="c" title={tn('settings.tab.changed', counts[item.id])}>{counts[item.id]}</span>
      {/if}
    </button>
  {/each}
</nav>

<style>
  nav {
    position: absolute;
    left: var(--page-margin);
    top: var(--page-content-top);
    width: var(--snav-w);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  button {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    text-align: left;
    padding: 10px 12px 10px 14px;
    border-radius: var(--r-control);
    font-weight: var(--fw-semi);
    font-size: var(--fs-row);
    color: var(--mute);
    transition:
      color var(--dur-button) ease,
      background-color var(--dur-button) ease;
  }
  button:hover {
    color: var(--fg);
    background: var(--ui-hover);
  }
  button[aria-current] {
    color: var(--fg);
    background: var(--ui-hover);
  }
  button[aria-current]::before {
    content: '';
    position: absolute;
    left: 0;
    top: 9px;
    bottom: 9px;
    width: 2px;
    border-radius: 2px;
    background: var(--cream);
  }
  /* One line per tab: a label too long for the column is cut with an ellipsis (its full text in the title). */
  .l {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  button {
    gap: 8px;
  }
  .c {
    flex: none;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: var(--r-badge);
    font-size: var(--fs-tiny);
    font-weight: var(--fw-bold);
    display: grid;
    place-items: center;
    background: var(--count-bg);
    color: var(--count-ink);
  }
</style>
