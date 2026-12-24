<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte'
  import { t, tn } from '../../lib/i18n/index.svelte'
  import { SETTINGS_LAYOUT, unplacedDefinitions, type SettingsTabId } from '../../lib/settings/layout'
  import { useStores } from '../../lib/state/context'
  import {
    definitionRow,
    rowHint,
    rowLabel,
    searchRows,
    searchText,
    untestedDefinitions,
    type RowContext,
  } from '../../lib/state/settingsView'
  import Button from '../../lib/ui/Button.svelte'
  import PageTitle from '../PageTitle.svelte'
  import SettingRow from './SettingRow.svelte'
  import SettingsNav from './SettingsNav.svelte'
  import UntestedFold from './UntestedFold.svelte'
  import RecommendedBlock from './RecommendedBlock.svelte'
  import UpscalingCallout from './UpscalingCallout.svelte'
  import DlssNrSection from './DlssNrSection.svelte'
  import FrameWarpSection from './FrameWarpSection.svelte'
  import LinuxSection from './LinuxSection.svelte'
  import { provideTouch } from './saveContext'
  import { SETTINGS_TABS, TAB_LABEL } from './tabs'

  /** The tab to open on (another page's link); the first one otherwise. */
  let { tab: opening }: { tab?: SettingsTabId } = $props()

  const stores = useStores()
  const { settings, uiScale, motion } = stores

  /** How long "Saved" stays on. */
  const SAVED_MS = 2200

  // svelte-ignore state_referenced_locally
  let tab = $state<SettingsTabId>(opening ?? 'graphics')
  let query = $state('')
  let panel: HTMLDivElement | undefined = $state()

  const ctx: RowContext = $derived({
    config: settings.config,
    values: settings.values,
    definitions: settings.definitions,
    defaultLaunch: settings.defaultLaunch,
    app: { language: settings.config.language, theme: settings.theme, uiSize: uiScale.setting },
  })

  const counts = $derived(
    Object.fromEntries(SETTINGS_TABS.map(({ id }) => [id, settings.modifiedCount(id)])) as Record<
      SettingsTabId,
      number
    >,
  )
  const total = $derived(Object.values(counts).reduce((sum, n) => sum + n, 0))

  // The definitions no row places: the others on Advanced after its rows, the untested ones in the fold.
  const unplaced = $derived(unplacedDefinitions(settings.definitions))
  const otherRows = $derived(unplaced.filter((d) => !d.advanced && !d.launchOnly).map(definitionRow))
  const untested = $derived(untestedDefinitions(settings.definitions))

  const searching = $derived(query.trim() !== '')
  // What search shows: the rows of each tab that hold the query.
  const sections = $derived(
    searching
      ? searchRows(
          query,
          (row) => searchText(rowLabel(row, settings.definitions), row.label),
          (row) => searchText(rowHint(row, settings.definitions), row.hint),
          { advanced: unplaced.filter((d) => !d.launchOnly).map(definitionRow) },
        )
      : [],
  )

  // "Saved": a write the player's change caused has gone through without an error. A write nobody here asked for (the
  // MFG default) shows nothing.
  let touched = false
  let savedVisible = $state(false)
  let savedTimer: ReturnType<typeof setTimeout> | undefined
  let lastSaves = untrack(() => settings.saves)

  function flash(): void {
    savedVisible = true
    clearTimeout(savedTimer)
    savedTimer = setTimeout(() => (savedVisible = false), SAVED_MS)
  }

  provideTouch((immediate = false) => {
    if (immediate) flash()
    else touched = true
  })

  const error = $derived(settings.error)

  $effect(() => {
    const saves = settings.saves
    const failed = error !== null
    untrack(() => {
      if (failed) {
        touched = false
        savedVisible = false
      } else if (saves > lastSaves && touched) {
        touched = false
        flash()
      }
      lastSaves = saves
    })
  })

  onDestroy(() => clearTimeout(savedTimer))

  onMount(() => {
    // The page shows the file as it is now.
    void settings.loadValues()
  })

  // A new tab starts at the top.
  $effect(() => {
    void tab
    if (panel) panel.scrollTop = 0
  })

  async function reset(): Promise<void> {
    touched = true
    await settings.resetTab(tab)
  }
</script>

<section class="settings">
  <div class="head">
    <div class="titles">
      <PageTitle text={t('settings.title')} animate={motion.animate} />
      <p class="sum">
        {total > 0 ? tn('settings.summary.changed', total) : t('settings.summary.none')}
      </p>
    </div>
    <div class="act">
      {#if savedVisible}
        <span class="saved">
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 6.5l2.5 2.5L10 3" /></svg>{t('settings.saved')}
        </span>
      {/if}
      <Button variant="ghost" onclick={() => void reset()}>{t('settings.reset_tab')}</Button>
      <label class="search">
        <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="5" /><path d="M11 11l4 4" /></svg>
        <input
          type="search"
          aria-label={t('settings.search.placeholder')}
          placeholder={t('settings.search.placeholder')}
          bind:value={query}
        />
      </label>
    </div>
  </div>
  {#if error}
    <p class="error" role="alert">{t('settings.error.save', { message: error })}</p>
  {/if}

  <SettingsNav {tab} {counts} onselect={(next) => (tab = next)} />

  <div class="panel spanel" bind:this={panel}>
    {#if searching}
      {#if sections.length === 0}
        <p class="empty">{t('settings.search.empty', { query: query.trim() })}</p>
      {:else}
        {#each sections as section (section.tab)}
          <div class="sec">
            <h3>{t(TAB_LABEL[section.tab])}</h3>
            {#each section.rows as row (row.id)}
              <SettingRow {row} {ctx} />
            {/each}
          </div>
        {/each}
      {/if}
    {:else}
      {#key tab}
        <!-- The launcher's advice for this PC, first: on the two tabs whose rows it sets. -->
        {#if tab === 'graphics' || tab === 'upscaling'}
          <div class="sec reco-sec">
            <RecommendedBlock />
          </div>
        {/if}
        {#each SETTINGS_LAYOUT[tab] as section, i (section.id)}
          <div class="sec" class:stagger={motion.animate} style:--i={i}>
            {#if tab === 'upscaling' && i === 0}
              <UpscalingCallout />
            {/if}
            <h3>{t(section.title)}</h3>
            {#each section.rows as row (row.id)}
              <SettingRow {row} {ctx} />
            {/each}
            {#if tab === 'upscaling' && section.id === 'upscaling'}
              <!-- DLSS 5 (Neural Rendering) works over DLSS upscaling: right after it, RTX cards only. -->
              <DlssNrSection />
            {/if}
            {#if tab === 'upscaling' && section.id === 'frame_generation'}
              <!-- Frame Warp's DLL (Reflex 2): right after NVIDIA Reflex, RTX cards only. -->
              <FrameWarpSection />
            {/if}
          </div>
          {#if tab === 'paths' && section.id === 'folders'}
            <LinuxSection />
          {/if}
        {/each}
        {#if tab === 'advanced'}
          {#if otherRows.length > 0}
            <div class="sec" class:stagger={motion.animate} style:--i={SETTINGS_LAYOUT.advanced.length}>
              <h3>{t('settings.advanced.section.other')}</h3>
              {#each otherRows as row (row.id)}
                <SettingRow {row} {ctx} />
              {/each}
            </div>
          {/if}
          {#if untested.length > 0}
            <UntestedFold definitions={untested} {ctx} animate={motion.animate} />
          {/if}
        {/if}
      {/key}
    {/if}
  </div>
</section>

<style>
  .settings {
    position: absolute;
    inset: 0;
  }
  .head {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-head-top);
    display: flex;
    align-items: flex-end;
    gap: 20px;
  }
  .titles {
    flex: 1;
    min-width: 0;
  }
  .sum {
    color: var(--mute);
    margin-top: 9px;
    font-size: var(--fs-row);
    font-variant-numeric: tabular-nums;
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .saved {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-hint);
    color: var(--ok);
    margin-right: 4px;
  }
  .saved svg {
    width: 12px;
    height: 12px;
    stroke: currentColor;
    stroke-width: 2;
    fill: none;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: var(--search-w);
    height: var(--search-h);
    padding: 0 12px;
    border-radius: var(--r-control);
    background: var(--ui-hover);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--sub);
    font-size: 13px;
  }
  .search input {
    width: 100%;
    color: var(--fg);
    font-size: 13px;
  }
  .search input::placeholder {
    color: var(--sub);
  }
  .search svg {
    width: 15px;
    height: 15px;
    stroke: currentColor;
    fill: none;
    stroke-width: 1.8;
    flex: none;
  }
  .error {
    position: absolute;
    left: var(--spanel-left);
    right: var(--page-margin);
    top: calc(var(--page-content-top) - 26px);
    font-size: var(--fs-hint);
    color: var(--bad);
  }
  .panel {
    position: absolute;
    left: var(--spanel-left);
    right: var(--page-margin);
    top: var(--page-content-top);
    bottom: var(--page-content-bottom);
    padding: var(--spanel-pad);
    overflow: auto;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  .panel::-webkit-scrollbar {
    width: 8px;
  }
  .panel::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .empty {
    padding: 24px 0;
    color: var(--mute);
    font-size: var(--fs-row);
  }
  .panel :global(.sec) {
    padding-top: 16px;
  }
  .panel :global(.sec h3) {
    margin-bottom: 2px;
    font-size: var(--fs-section);
    font-weight: var(--fw-label);
    font-stretch: var(--stretch-mid);
    letter-spacing: var(--tracking-section);
    text-transform: uppercase;
    color: var(--sub);
  }
  .panel :global(.sec > h3 + .row) {
    border-top: 0;
  }
  .panel :global(.stagger) {
    animation: sec-in 380ms var(--ease-out) backwards;
    animation-delay: calc(min(var(--i, 0), 6) * 45ms);
  }
  @keyframes sec-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
</style>
