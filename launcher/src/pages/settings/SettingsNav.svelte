<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import type { SettingsTabId } from '../../lib/settings/layout'
  import { SETTINGS_TABS } from './tabs'

  let {
    tab,
    counts,
    onselect,
  }: {
    /** None while a search shows rows of every tab. */
    tab: SettingsTabId | null
    counts: Record<SettingsTabId, number>
    onselect: (tab: SettingsTabId) => void
  } = $props()
</script>

<nav aria-label={t('settings.nav.label')}>
  {#each SETTINGS_TABS as item (item.id)}
    <button
      type="button"
      aria-current={tab === item.id ? 'page' : undefined}
      title={counts[item.id] > 0 ? tn('settings.tab.changed', counts[item.id]) : undefined}
      onclick={() => onselect(item.id)}
    >
      <span class="l">{t(item.label)}</span>
      {#if counts[item.id] > 0}
        <span class="dot" data-testid="changed-{item.id}"></span>
        <span class="sr">{tn('settings.tab.changed', counts[item.id])}</span>
      {/if}
    </button>
  {/each}
</nav>

<style>
  nav {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  button {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 37px;
    padding: 6px 12px 6px 14px;
    text-align: left;
    border-radius: var(--r-control);
    font-weight: var(--fw-semi);
    font-size: var(--fs-row);
    color: var(--mute);
    transition:
      color var(--dur-button) ease,
      background-color var(--dur-button) ease;
  }
  button:hover,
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
  .l {
    min-width: 0;
    line-height: 1.25;
  }
  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: var(--r-round);
    background: var(--accent);
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
