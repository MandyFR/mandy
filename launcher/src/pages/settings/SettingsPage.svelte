<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte'
  import { t, tn, type MessageId } from '../../lib/i18n/index.svelte'
  import { SETTINGS_LAYOUT, unplacedDefinitions, type LayoutRow, type SettingsTabId } from '../../lib/settings/layout'
  import type { ProfileId } from '../../lib/settings/profiles'
  import { cardName } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import { recommendedProfile } from '../../lib/state/recommended'
  import { onMac } from '../../lib/util'
  import {
    advancedSections,
    definitionRow,
    hasPlace,
    nativeLack,
    matches,
    rowHint,
    rowLabel,
    searchRows,
    searchText,
    untestedDefinitions,
    type RowContext,
  } from '../../lib/state/settingsView'
  import { PROFILE_LABEL, shortCard } from '../../lib/state/upscalingLabel'
  import PageTitle from '../PageTitle.svelte'
  import ControlsHint from './ControlsHint.svelte'
  import DlssNrSection from './DlssNrSection.svelte'
  import FrameWarpSection from './FrameWarpSection.svelte'
  import { HelpTopic, provideHelp } from './help.svelte'
  import HelpCard from './HelpCard.svelte'
  import Profiles from './Profiles.svelte'
  import LinuxSection from './LinuxSection.svelte'
  import ResetAll from './ResetAll.svelte'
  import { provideTouch } from './saveContext'
  import SettingRow from './SettingRow.svelte'
  import SettingsNav from './SettingsNav.svelte'
  import { SETTINGS_TABS, TAB_LABEL } from './tabs'
  import UntestedFold from './UntestedFold.svelte'
  import UpscalingCallout from './UpscalingCallout.svelte'
  import PictureCard from './PictureCard.svelte'
  import VideoMemoryCard from './VideoMemoryCard.svelte'

  /** The tab to open on (another page's link); the first one otherwise. */
  let { tab: opening }: { tab?: SettingsTabId } = $props()

  const stores = useStores()
  const { settings, hardware, uiScale, motion } = stores

  /** How long "Saved" stays on. */
  const SAVED_MS = 2200

  // svelte-ignore state_referenced_locally
  let tab = $state<SettingsTabId>(opening ?? 'image')
  let query = $state('')
  let panel: HTMLDivElement | undefined = $state()

  const topic = new HelpTopic()
  provideHelp(topic)

  const ctx: RowContext = $derived({
    config: settings.config,
    values: settings.values,
    definitions: settings.definitions,
    defaultLaunch: settings.defaultLaunch,
    app: {
      language: settings.config.language,
      theme: settings.theme,
      uiSize: uiScale.setting,
      minimizeWhilePlaying: stores.playWindow.on,
      countPlays: settings.config.countPlays,
    },
  })

  const counts = $derived(
    Object.fromEntries(SETTINGS_TABS.map(({ id }) => [id, settings.modifiedCount(id)])) as Record<
      SettingsTabId,
      number
    >,
  )

  /** The switch of a launcher that has nobody to tell is not there, nor is a row that does nothing for now. */
  const offered = (row: LayoutRow): boolean =>
    (row.id !== 'countPlays' || stores.liveCount) &&
    (row.id !== 'engine' || stores.engine.offered) &&
    (row.id !== 'clearNative' || stores.engine.made > 0) &&
    (row.id !== 'texturesAhead' || stores.textures.offered) &&
    (row.id !== 'cardTextures' || stores.cardTextures.offered) &&
    hasPlace(row, ctx) &&
    // (What the chosen engine has nothing for.)
    !(
      stores.engine.native &&
      nativeLack(
        row,
        'default',
        settings.definitions.find((d) => d.key === row.id),
      ) === 'native.row.none'
    )

  // The definitions no row places: on Advanced, each under its heading, the untested ones in the fold.
  const unplaced = $derived(unplacedDefinitions(settings.definitions))
  const shown = $derived(
    tab === 'advanced'
      ? advancedSections(settings.definitions)
      : SETTINGS_LAYOUT[tab].filter((section) => section.rows.some(offered)),
  )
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
          .map((section) => ({ ...section, rows: section.rows.filter(offered) }))
          .filter((section) => section.rows.length > 0)
      : [],
  )
  // The two sections that are no rows of the layout are found by their names and what they say.
  const holds = (...ids: MessageId[]): boolean => ids.some((id) => matches(query, t(id)))
  // (Neither is for a Mac: they are DLLs of NVIDIA's.)
  const ofNvidia = !onMac()
  const foundDlssNr = $derived(
    ofNvidia && searching && holds('settings.upscaling.dlssNr.label', 'settings.upscaling.dlssNr.hint'),
  )
  const foundFrameWarp = $derived(
    ofNvidia && searching && holds('settings.upscaling.section.frame_warp', 'settings.upscaling.frameWarp.hint'),
  )
  /** The keys, the mouse and the button icons are the game's own menu's: a search for them says where they are. */
  const foundControls = $derived(searching && holds('settings.controls.title', 'settings.controls.words'))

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
    // The page shows the file as it is now, and DittoSR's if it was put there since.
    void settings.loadValues()
    void stores.ditto.refresh()
    void stores.displays.refresh()
    void stores.textures.refresh()
    void stores.cardTextures.refresh()
    void stores.playtime.refresh()
  })

  // A new tab, or a search, starts at the top, with the help of its first row.
  $effect.pre(() => {
    void [tab, query]
    untrack(() => topic.clear())
    if (panel) panel.scrollTop = 0
  })

  async function reset(): Promise<void> {
    touched = true
    await settings.resetTab(tab)
  }

  // Under the title: what was just applied, with the way back, else the profile that suits this card.
  const profile = $derived(settings.profile(hardware.current))
  const applied = $derived(settings.undoable === 'profile')
  const summary = $derived.by((): string => {
    if (applied) {
      return profile
        ? t('settings.summary.applied', { profile: t(PROFILE_LABEL[profile]) })
        : t('settings.summary.own_back')
    }
    const advised: ProfileId | null = recommendedProfile(hardware.current)
    const card = cardName(hardware.current)
    return advised && card
      ? t('settings.summary.advised', { profile: t(PROFILE_LABEL[advised]), card: shortCard(card) })
      : t('settings.summary.choose')
  })

  function undo(): void {
    settings.undoChange()
    touched = true
  }
</script>

<section class="settings">
  <div class="head">
    <div class="titles">
      <PageTitle text={t('settings.title')} animate={motion.animate} />
      <p class="sum">
        <span role="status">{summary}</span>
        {#if applied}
          <button type="button" class="undo" onclick={undo}>{t('settings.profile.undo')}</button>
        {/if}
        {#if stores.run.active}
          <span class="later">{t('settings.summary.next_start')}</span>
        {/if}
      </p>
    </div>
    <div class="act">
      {#if savedVisible}
        <span class="saved">
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 6.5l2.5 2.5L10 3" /></svg>{t('settings.saved')}
        </span>
      {/if}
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

  <div class="profiles">
    <Profiles />
  </div>

  <div class="nav">
    <SettingsNav
      tab={searching ? null : tab}
      {counts}
      onselect={(next) => {
        query = ''
        tab = next
      }}
    />
    {#if !searching && counts[tab] > 0}
      <button type="button" class="reset" title={tn('settings.tab.changed', counts[tab])} onclick={() => void reset()}>
        {t('settings.reset_tab')}
      </button>
    {/if}
    <ResetAll changed={Object.values(counts).some((n) => n > 0)} />
    <ControlsHint />
  </div>

  <div class="panel" bind:this={panel} data-testid="settings-panel">
    {#if error}
      <p class="error" role="alert">{t('settings.error.save', { message: error })}</p>
    {/if}
    {#if searching}
      {#if foundControls}<ControlsHint found />{/if}
      {#if sections.length === 0 && !foundDlssNr && !foundFrameWarp && !foundControls}
        <p class="empty">{t('settings.search.empty', { query: query.trim() })}</p>
      {/if}
      {#each sections as section (section.tab)}
        <div class="sec">
          <h3>{t(TAB_LABEL[section.tab])}</h3>
          {#each section.rows as row (row.id)}
            <SettingRow {row} {ctx} />
          {/each}
        </div>
      {/each}
      {#if foundDlssNr}<div class="sec"><DlssNrSection /></div>{/if}
      {#if foundFrameWarp}<div class="sec"><FrameWarpSection /></div>{/if}
    {:else}
      {#key tab}
        {#each shown as section, i (section.id)}
          <div class="sec" class:stagger={motion.animate} style:--i={i}>
            {#if tab === 'image' && i === 0}
              <UpscalingCallout />
            {/if}
            <h3>{t(section.title)}</h3>
            {#each section.rows.filter(offered) as row (row.id)}
              <SettingRow {row} {ctx} />
            {/each}
            {#if section.id === 'quality' && ofNvidia}
              <!-- DLSS 5 (Neural Rendering) works over DLSS upscaling: right after it, RTX cards only. -->
              <DlssNrSection />
            {/if}
            {#if section.id === 'smoothness' && ofNvidia}
              <!-- Frame Warp's DLL (Reflex 2): right after NVIDIA Reflex, RTX cards only. -->
              <FrameWarpSection />
            {/if}
          </div>
          {#if tab === 'paths' && section.id === 'folders'}
            <LinuxSection />
          {/if}
        {/each}
        {#if tab === 'advanced' && untested.length > 0}
          <UntestedFold definitions={untested} {ctx} animate={motion.animate} />
        {/if}
      {/key}
    {/if}
  </div>

  <div class="side">
    {#if onMac()}<PictureCard />{/if}
    <VideoMemoryCard />
    <HelpCard {topic} />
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
    top: var(--settings-head-top);
    display: flex;
    align-items: center;
    gap: 20px;
  }
  .titles {
    flex: 1;
    min-width: 0;
  }
  .sum {
    margin-top: 7px;
    font-size: var(--fs-row);
    line-height: 20px;
    color: var(--mute);
  }
  .undo {
    margin-left: 6px;
    font-weight: var(--fw-bold);
    color: var(--fg);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .undo:hover {
    text-decoration-color: currentColor;
  }
  .later::before {
    content: '· ';
  }
  .act {
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .saved {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-hint);
    color: var(--ok);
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
    width: calc(var(--search-w) + 18px);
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
  .profiles {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--profiles-top);
  }
  .nav {
    position: absolute;
    left: var(--page-margin);
    top: var(--settings-top);
    width: var(--snav-w);
  }
  .reset {
    margin: 12px 0 0 14px;
    padding: 0;
    text-align: left;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .reset:hover {
    color: var(--fg);
  }
  .panel,
  .side {
    position: absolute;
    top: var(--settings-top);
    bottom: var(--playbar-h);
    overflow-y: auto;
    scrollbar-gutter: stable;
  }
  .panel {
    left: calc(var(--page-margin) + var(--snav-w) + var(--settings-gap));
    right: calc(var(--page-margin) + var(--help-w) + var(--settings-gap));
    padding: 6px 4px 16px 10px;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel) var(--r-panel) 0 0;
    box-shadow: var(--shadow-panel);
  }
  .side {
    right: var(--page-margin);
    width: var(--help-w);
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-bottom: 14px;
    scrollbar-gutter: auto;
  }
  .side > :global(*) {
    flex: none;
  }
  .panel::-webkit-scrollbar,
  .side::-webkit-scrollbar {
    width: 6px;
  }
  .panel::-webkit-scrollbar-thumb,
  .side::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .error {
    margin: 8px 14px 0;
    font-size: var(--fs-hint);
    color: var(--bad);
  }
  .empty {
    padding: 24px 14px;
    color: var(--mute);
    font-size: var(--fs-row);
  }
  .panel :global(.sec) {
    padding-top: 10px;
  }
  .panel :global(.sec h3) {
    margin: 0 14px 4px;
    font-size: var(--fs-hint);
    font-weight: var(--fw-semi);
    color: var(--sub);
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
