<script lang="ts">
  import PlayPage from '../pages/play/PlayPage.svelte'
  import BenchmarkPage from '../pages/benchmark/BenchmarkPage.svelte'
  import SetupPage from '../pages/setup/SetupPage.svelte'
  import SettingsPage from '../pages/settings/SettingsPage.svelte'
  import ConsolePage from '../pages/console/ConsolePage.svelte'
  import ModsPage from '../pages/mods/ModsPage.svelte'
  import type { SettingsTabId } from '../lib/settings/layout'
  import { panelId, tabId, type Page } from './routes'

  let {
    page,
    settingsTab,
    introing,
    uiin,
  }: { page: Page; settingsTab?: SettingsTabId; introing: boolean; uiin: boolean } = $props()
</script>

<!--
  The pages come in later tasks: each fills this panel.
  data-vt-enters: the page comes in unseen, then faint, so a press lost to a page change is replayed on it only once it
  is fairly visible (withViewTransition).
-->
<div
  class="page"
  data-vt-enters
  class:wait={introing && !uiin}
  class:enter={introing && uiin}
  role="tabpanel"
  id={panelId(page)}
  aria-labelledby={tabId(page)}
  data-for={page}
>
  {#if page === 'play'}<PlayPage />{/if}
  {#if page === 'benchmark'}<BenchmarkPage />{/if}
  {#if page === 'setup'}<SetupPage />{/if}
  {#if page === 'settings'}<SettingsPage tab={settingsTab} />{/if}
  {#if page === 'mods'}<ModsPage />{/if}
  {#if page === 'console'}<ConsolePage />{/if}
</div>

<style>
  .page {
    position: absolute;
    inset: 0;
    z-index: 5;
  }
  /*
   * The page is named only while a page change runs. A named element is a backdrop root at all times (CSS View
   * Transitions 1, 2.1.1): the dark cards inside it would blur nothing and show the scene sharp through their fill.
   */
  :global(:root:active-view-transition) .page {
    view-transition-name: page;
  }
  .page.wait {
    opacity: 0;
  }
  .page.enter {
    z-index: 22;
  }
</style>
