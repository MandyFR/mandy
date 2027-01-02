<script lang="ts">
  import { onMount, tick } from 'svelte'
  import type { ImportedMod, ModKind, ModStatus } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import {
    CHANGE_TEXT,
    KIND_LABEL,
    SECTIONS,
    chainShare,
    comesWith,
    dependantsOf,
    describe,
    found,
    kindsOf,
    lackOf,
    modsSummary,
    namesOf,
    shelve,
    type ModSection,
  } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import Tooltip from '../../lib/ui/Tooltip.svelte'
  import PageTitle from '../PageTitle.svelte'
  import Card from '../setup/Card.svelte'
  import ModCard from './ModCard.svelte'
  import ModRow from './ModRow.svelte'
  import ModSettings from './ModSettings.svelte'
  import OrderCard from './OrderCard.svelte'
  import ProfilesCard from './ProfilesCard.svelte'
  import RecoveryCard from './RecoveryCard.svelte'
  import SettingsToggle from './SettingsToggle.svelte'
  import SourcesCard from './SourcesCard.svelte'
  import VersionsCard from './VersionsCard.svelte'

  const { mods, modImport, motion, settings } = useStores()

  /** The section the player chose; until then, what they have, or the list when they have none. */
  let picked = $state<ModSection | null>(null)
  /** What is typed in the search: the page then shows all that matches, wherever it is. */
  let query = $state('')
  /** The kind the player looks for; null shows every one. */
  let kind = $state<ModKind | null>(null)
  /** The mod whose card is shown, once the player chose one. */
  let chosen = $state<string | null>(null)
  /** The mod that was just installed or removed: its card stays, though its row went to another section. */
  let changed = $state<string | null>(null)
  /** The mod whose settings are shown under its row: the first file the game loads it by. */
  let opened = $state<string | null>(null)
  /** The question a mod's card asks before the change: nobody here tried it, or others stop working without it. */
  let ask = $state<{ id: string; what: 'install' | 'remove' } | null>(null)
  /** The mod whose card's button is pointed at: its row's button opened the card, and the next press is there. */
  let pointed = $state<string | null>(null)
  let list = $state<HTMLElement>()
  let side = $state<HTMLElement>()

  const all = $derived(mods.report?.mods ?? [])
  const imported = $derived(mods.report?.imported ?? [])
  const others = $derived(mods.report?.others ?? [])
  const kinds = $derived(kindsOf(all.filter((mod) => mod.state === 'notInstalled')))
  const summary = $derived(modsSummary(all))
  const here = $derived(summary.installed + imported.length + others.length)
  const updates = $derived(all.filter((mod) => mod.state === 'update' && !mod.withdrawn))
  const section = $derived<ModSection>(picked ?? (mods.report !== null && here === 0 ? 'browse' : 'installed'))
  const searching = $derived(query.trim() !== '')
  const count = $derived<Partial<Record<ModSection, number>>>({ installed: here, updates: updates.length })

  const shelves = $derived.by(() => {
    if (searching) {
      return shelve(
        all.filter((mod) => found(query, [mod.name, mod.author, describe(mod.pitch, i18n.lang), ...mod.parts])),
        null,
      )
    }
    if (section === 'browse') return { ...shelve(all, kind), here: [] }
    return { ...shelve([], null), here: section === 'installed' ? shelve(all, null).here : [] }
  })
  const shown = $derived(
    !searching && section === 'updates'
      ? updates
      : [...shelves.here, ...shelves.ready, ...shelves.untried, ...shelves.waiting],
  )
  const shownImported = $derived(
    searching
      ? imported.filter((mod) => found(query, [mod.name, mod.from, ...mod.parts]))
      : section === 'installed'
        ? imported
        : [],
  )
  const shownOthers = $derived(
    searching ? others.filter((file) => found(query, [file.name])) : section === 'installed' ? others : [],
  )
  /** The first one stands in until one is chosen, and when the page no longer shows the one that was. */
  const current = $derived(
    shown.find((mod) => mod.id === chosen) ??
      (changed !== null && changed === chosen ? all.find((mod) => mod.id === chosen) : undefined) ??
      shown[0] ??
      null,
  )
  const blocked = $derived(mods.blocked)
  const without = $derived(settings.config.launch.withoutMods)
  /** The last game ended with an error while mods were on: what to try is offered once, whatever the section. */
  const offers = $derived(mods.report?.recovery.failed === true && !without)
  const last = $derived(mods.report?.history.undo ?? null)

  /** A profile keeps which mods are on: there is nothing to keep before the first one, nor a card to read. */
  const profiles = $derived(mods.report?.profiles)
  const profilesUseful = $derived(
    mods.report !== null &&
      (!profiles || profiles.pending || profiles.active !== 'Default' || profiles.saved.length > 0 || here > 0),
  )

  /** What is said where there is nothing to show. */
  const nothing = $derived.by((): string | null => {
    if (!mods.report) return mods.loading ? t('mods.loading') : t('mods.empty')
    if (shown.length + shownImported.length + shownOthers.length > 0) return null
    if (searching) return t('mods.search.none', { query: query.trim() })
    if (section === 'installed') return t('mods.installed.none')
    if (section === 'updates') return t('mods.updates.none')
    if (section === 'browse') return t('mods.empty')
    if (section === 'recovery' || section === 'order') return null
    return profilesUseful ? null : t('mods.profile.none')
  })

  // Written out in full so that `pnpm i18n` sees every id.
  const SECTION: Record<ModSection, MessageId> = {
    installed: 'mods.nav.installed',
    browse: 'mods.nav.browse',
    updates: 'mods.nav.updates',
    profiles: 'mods.nav.profiles',
    recovery: 'mods.nav.recovery',
    order: 'mods.nav.order',
  }

  const cardOf = (): HTMLElement | null => side?.querySelector<HTMLElement>('[data-testid="mod-card"]') ?? null
  const rowOf = (id: string): HTMLButtonElement | null =>
    list?.querySelector<HTMLButtonElement>(`[data-mod="${id}"] button`) ?? null

  function open(next: ModSection): void {
    picked = next
    query = ''
    changed = null
    ask = null
    pointed = null
  }

  function playWithout(): void {
    settings.setLaunch('withoutMods', true)
    void mods.failureSeen()
  }

  /** Shows the card of `mod`. Chosen from the keyboard, the card takes the focus: its buttons are the next ones. */
  async function choose(mod: ModStatus, keyboard: boolean): Promise<void> {
    chosen = mod.id
    changed = null
    ask = null
    pointed = null
    if (!keyboard) return
    await tick()
    cardOf()?.focus()
  }

  /** Escape on the card: a question is answered no, then the keyboard goes back to the mod's row. */
  function leave(event: KeyboardEvent, mod: ModStatus): void {
    if (event.key !== 'Escape' || event.defaultPrevented) return
    event.preventDefault()
    if (ask) void cancel()
    else rowOf(mod.id)?.focus()
  }

  async function cancel(): Promise<void> {
    ask = null
    pointed = null
    await tick()
    cardOf()?.focus()
  }

  /** The button that was pressed left with the change (its mod went to another section): the keyboard stays on the mod. */
  async function keepFocus(id: string, onCard: boolean): Promise<void> {
    await tick()
    if (document.activeElement && document.activeElement !== document.body) return
    const row = onCard ? null : rowOf(id)
    if (row) row.focus()
    else cardOf()?.focus()
  }

  /** Runs a change of `mod`, its card shown, and keeps the keyboard where it was. */
  async function during(mod: ModStatus, change: () => Promise<unknown>): Promise<void> {
    const onCard = side?.contains(document.activeElement) ?? false
    chosen = mod.id
    changed = mod.id
    ask = null
    pointed = null
    await change()
    await keepFocus(mod.id, onCard)
  }

  /** What the player must know before the first install of `mod`, which its card says: the row's button opens it. */
  const toldFirst = (mod: ModStatus): boolean =>
    mod.state === 'notInstalled' && (mod.tried === null || mod.missingNeeds.length > 0)

  /** Installs what the mod lacks first, when the launcher has it: one press for the player. */
  const install = (mod: ModStatus): Promise<void> => during(mod, () => mods.bring(mod.id, comesWith(mod, all), true))
  /** Makes a mod that is there work again: what it runs on is installed, or turned on. */
  const mend = (mod: ModStatus): Promise<void> => during(mod, () => mods.bring(mod.id, comesWith(mod, all), false))

  /** The row's button installs what `mod` runs on too: its card is open, and the button says so. */
  const installsBoth = (mod: ModStatus): boolean =>
    current?.id === mod.id && mod.state === 'notInstalled' && mod.tried !== null && comesWith(mod, all).length > 0

  /** The row's button. */
  async function fromRow(mod: ModStatus): Promise<void> {
    if (!toldFirst(mod) || installsBoth(mod)) return install(mod)
    chosen = mod.id
    pointed = mod.id
    ask = mod.tried === null ? { id: mod.id, what: 'install' } : null
    await tick()
    cardOf()?.querySelector<HTMLButtonElement>('.acts button')?.focus()
  }

  /** The card's button: one nobody here tried is asked about once. */
  async function fromCard(mod: ModStatus): Promise<void> {
    if (mod.state === 'notInstalled' && mod.tried === null && ask?.id !== mod.id) return question(mod, 'install')
    return install(mod)
  }

  async function remove(mod: ModStatus): Promise<void> {
    if (dependantsOf(mod, all).length > 0 && ask?.id !== mod.id) return question(mod, 'remove')
    return during(mod, () => mods.remove(mod.id))
  }

  async function question(mod: ModStatus, what: 'install' | 'remove'): Promise<void> {
    ask = { id: mod.id, what }
    await tick()
    cardOf()?.querySelector<HTMLButtonElement>('.ask button')?.focus()
  }

  /** Whether the settings of the mod the game loads by `files` are shown; null for a mod without any. */
  const settingsOf = (files: string[]): boolean | null =>
    files[0] !== undefined && mods.report?.settings.includes(files[0]) ? opened === files[0] : null
  function openSettings(files: string[]): void {
    opened = opened === files[0] ? null : (files[0] ?? null)
  }

  /** Why an imported mod does nothing, or is no longer what was imported; null when all is well. */
  function troubleOf(mod: ImportedMod): string | null {
    if (mod.changed.length > 0) return t('mods.changed_files', { files: mod.changed.join(', ') })
    const [need] = mod.missingNeeds
    if (mod.off || need === undefined) return null
    const isIt = (file: string): boolean => file.toLowerCase() === need.toLowerCase()
    const off =
      all.some((other) => other.off && other.files.some(isIt)) ||
      imported.some((other) => other.off && other.files.some(isIt)) ||
      others.some((other) => !other.enabled && isIt(other.name))
    return t(off ? 'mods.broken.off' : 'mods.broken.missing', { name: need })
  }

  // The mod that a refused import runs on: the player asked to see it.
  $effect(() => {
    const wanted = modImport.wanted
    if (wanted === null || all.length === 0) return
    modImport.seen()
    const mod = all.find((other) => other.id === wanted)
    if (!mod) return
    open(mod.state === 'notInstalled' ? 'browse' : 'installed')
    kind = null
    void choose(mod, true).then(() => rowOf(mod.id)?.scrollIntoView?.({ block: 'nearest' }))
  })

  // What was imported is shown where it went.
  $effect(() => {
    if (modImport.state.kind === 'importing') open('installed')
  })

  onMount(() => {
    void mods.refresh()
  })
</script>

{#snippet sheet(name: string, files: string[])}
  {#if settingsOf(files)}<li class="sheet"><ModSettings {name} {files} /></li>{/if}
{/snippet}

{#snippet shelf(title: MessageId, items: ModStatus[], body?: MessageId)}
  {#if items.length > 0}
    <section aria-label={t(title)}>
      <h3>{t(title)}</h3>
      {#if body}<p class="why">{t(body)}</p>{/if}
      <ul>
        {#each items as mod (mod.id)}
          <ModRow
            {mod}
            plus={namesOf(mod.missingMods, all)}
            both={installsBoth(mod)}
            lack={lackOf(mod, all)}
            mendable={comesWith(mod, all).length > 0}
            selected={current?.id === mod.id}
            working={mods.working === mod.id || mods.asked?.id === mod.id}
            progress={mods.asked?.id === mod.id ? chainShare(mods.progress, mods.asked.chain) : null}
            disabled={blocked !== null}
            settings={settingsOf(mod.files)}
            onselect={(keyboard) => void choose(mod, keyboard)}
            oninstall={() => void fromRow(mod)}
            onmend={() => void mend(mod)}
            ontoggle={(on) => void mods.toggle(mod.files, on)}
            onsettings={() => openSettings(mod.files)}
          />
          {@render sheet(mod.name, mod.files)}
        {/each}
      </ul>
    </section>
  {/if}
{/snippet}

<div class="mods">
  <div class="head">
    <PageTitle text={t('mods.title')} animate={motion.animate} />
    <p
      class="sum"
      class:warn={blocked === 'running' || (without && blocked !== 'no-exe')}
      data-testid="mods-summary"
      aria-live="polite"
    >
      {#if blocked === 'no-exe'}
        {t('mods.summary.no_exe')}
      {:else if blocked === 'running'}
        {t('mods.blocked.running')}
      {:else if without}
        {t('mods.recovery.off_now')}
      {:else if mods.report}
        {t('mods.summary.counts', { ...summary, installed: here })}
      {/if}
    </p>
    <!-- Two pickers: the system's own window picks files or a folder, never both. -->
    <div class="bring">
      {#if last}
        <Tooltip text={t(CHANGE_TEXT[last.what], { name: last.name })}>
          <Button variant="ghost" small disabled={blocked !== null} onclick={() => void mods.undo()}>
            {t('mods.undo.button')}
          </Button>
        </Tooltip>
      {/if}
      <Button variant="ghost" small disabled={blocked !== null} onclick={() => void modImport.pickFolder()}>
        {t('mods.import.folder')}
      </Button>
      <Button variant="primary" small disabled={blocked !== null} onclick={() => void modImport.pickFiles()}>
        {t('mods.import.button')}
      </Button>
    </div>
  </div>

  <div class="bar">
    <nav class="pills" aria-label={t('mods.nav.label')}>
      {#each SECTIONS as id (id)}
        <button type="button" aria-pressed={!searching && section === id} onclick={() => open(id)}>
          {t(SECTION[id])}{#if count[id]}&nbsp;<span class="count">{count[id]}</span>{/if}
        </button>
      {/each}
    </nav>
    <input
      type="search"
      aria-label={t('mods.search.label')}
      placeholder={t('mods.search.label')}
      bind:value={query}
      onkeydown={(event) => {
        if (event.key === 'Escape') query = ''
      }}
    />
  </div>

  <div class="list" aria-busy={mods.loading} bind:this={list}>
    {#if offers}
      <div class="offer" role="group" aria-labelledby="mods-offer">
        <p id="mods-offer">{t('mods.recovery.offer')}</p>
        <Button variant="ghost" small onclick={() => void mods.failureSeen()}>{t('mods.recovery.offer_no')}</Button>
        <Button variant="primary" small onclick={playWithout}>{t('mods.recovery.without')}</Button>
      </div>
    {/if}
    {#if section === 'browse' && !searching && kinds.length > 1}
      <div class="pills kinds" role="group" aria-label={t('mods.filter.label')}>
        <button type="button" aria-pressed={kind === null} onclick={() => (kind = null)}>{t('mods.filter.all')}</button>
        {#each kinds as id (id)}
          <button type="button" aria-pressed={kind === id} onclick={() => (kind = id)}>{t(KIND_LABEL[id])}</button>
        {/each}
      </div>
    {/if}
    {#if section === 'updates' && !searching}
      {@render shelf('mods.updates.title', updates)}
    {/if}
    {@render shelf('mods.section.here', shelves.here)}
    {#if shownImported.length > 0}
      <section aria-label={t('mods.import.title')}>
        <h3>{t('mods.import.title')}</h3>
        <p class="why">{t('mods.import.body')}</p>
        <ul>
          {#each shownImported as mod (mod.id)}
            {@const trouble = troubleOf(mod)}
            <li class="other" class:off={mod.off} data-mod={mod.id}>
              <span class="fname">
                <span id="name-{mod.id}">{mod.name}</span>
                <span class="fsize">
                  {[
                    mod.version,
                    mod.from ? t('mods.import.from', { file: mod.from }) : t('mods.import.by_hand'),
                    formatBytes(mod.size),
                    mod.off ? t('mods.state.off') : '',
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
                {#if trouble}<span class="fsize trouble">{trouble}</span>{/if}
              </span>
              <Button
                variant="ghost"
                small
                describedby="name-{mod.id}"
                disabled={blocked !== null}
                onclick={() => void mods.remove(mod.id)}
              >
                {t('mods.action.remove')}
              </Button>
              {#if settingsOf(mod.files) !== null}
                <SettingsToggle
                  name={mod.name}
                  open={settingsOf(mod.files) ?? false}
                  onclick={() => openSettings(mod.files)}
                />
              {/if}
              {#if mod.files.length > 0}
                <Switch
                  label={t('mods.switch', { name: mod.name })}
                  checked={!mod.off}
                  disabled={blocked !== null}
                  onchange={(on) => void mods.toggle(mod.files, on)}
                />
              {/if}
            </li>
            {@render sheet(mod.name, mod.files)}
          {/each}
        </ul>
      </section>
    {/if}
    {#if shownOthers.length > 0}
      <section aria-label={t('mods.others.title')}>
        <h3>{t('mods.others.title')}</h3>
        <ul>
          {#each shownOthers as file, i (file.name + String(file.enabled))}
            <li class="other" class:off={!file.enabled}>
              <span class="fname" id="other-{i}">{file.name}</span>
              <span class="fsize">
                {file.conflict
                  ? t('mods.others.conflict')
                  : file.enabled
                    ? formatBytes(file.size)
                    : `${formatBytes(file.size)} · ${t('mods.state.off')}`}
              </span>
              {#if !file.conflict}
                <Button
                  variant="ghost"
                  small
                  describedby="other-{i}"
                  disabled={blocked !== null}
                  onclick={() => void mods.adopt(file.name, [file.name])}
                >
                  {t('mods.import.adopt')}
                </Button>
              {/if}
              {#if settingsOf([file.name]) !== null}
                <SettingsToggle
                  name={file.name}
                  open={settingsOf([file.name]) ?? false}
                  onclick={() => openSettings([file.name])}
                />
              {/if}
              <Switch
                label={t('mods.switch', { name: file.name })}
                checked={file.enabled}
                disabled={blocked !== null || file.conflict}
                onchange={(on) => void mods.toggle([file.name], on)}
              />
            </li>
            {@render sheet(file.name, [file.name])}
          {/each}
        </ul>
      </section>
    {/if}
    {@render shelf('mods.section.ready', shelves.ready)}
    {@render shelf('mods.section.untried', shelves.untried, 'mods.section.untried_body')}
    {@render shelf('mods.section.waiting', shelves.waiting, 'mods.section.waiting_body')}
    {#if section === 'profiles' && !searching && profilesUseful}<ProfilesCard />{/if}
    {#if section === 'recovery' && !searching}<RecoveryCard />{/if}
    {#if section === 'order' && !searching}<OrderCard />{/if}
    {#if nothing}<p class="empty" role="status">{nothing}</p>{/if}
    {#if section === 'browse' && !searching}<SourcesCard />{/if}
    {#if section === 'updates' && !searching}<VersionsCard />{/if}
  </div>

  <div class="side" bind:this={side}>
    {#if current}
      {@const mod = current}
      <div role="presentation" onkeydown={(event) => leave(event, mod)}>
        <ModCard
          {mod}
          {all}
          ask={ask?.id === mod.id ? ask.what : null}
          pointed={pointed === mod.id}
          step={mods.asked?.id === mod.id ? (all.find((m) => m.id === mods.working && m.id !== mod.id) ?? null) : null}
          working={mods.working === mod.id || mods.asked?.id === mod.id}
          disabled={blocked !== null}
          release={mods.release(mod.id)}
          oninstall={() => void fromCard(mod)}
          onmend={() => void mend(mod)}
          onremove={() => void remove(mod)}
          onadopt={() => void mods.adopt(mod.name, mod.files)}
          oncancel={() => void cancel()}
          onopen={() => void mods.openPage(mod.id)}
          oncheck={() => void mods.checkRelease(mod.id)}
        />
      </div>
    {/if}
    <Card title={t('mods.about.title')}>
      <p class="note">{t('mods.about.body')}</p>
      {#if mods.report}
        <p class="path" data-testid="mods-folder">{mods.report.folder}</p>
      {/if}
      <button
        type="button"
        class="refresh"
        disabled={mods.loading || blocked === 'no-exe'}
        onclick={() => void mods.refresh()}
      >
        {t('mods.refresh')}
      </button>
    </Card>
  </div>
</div>

<style>
  .mods {
    position: absolute;
    inset: 0;
  }
  .head {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-head-top);
  }
  .sum {
    color: var(--mute);
    margin-top: 9px;
    font-size: var(--fs-row);
    min-height: 1.45em;
    font-variant-numeric: tabular-nums;
  }
  .sum.warn {
    color: var(--warn);
  }
  .bring {
    position: absolute;
    right: 0;
    top: 6px;
    display: flex;
    gap: 8px;
  }
  .bar {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-content-top);
    display: flex;
    justify-content: space-between;
    gap: var(--page-gap);
  }
  .pills {
    display: flex;
    gap: 6px;
  }
  .kinds {
    flex-wrap: wrap;
  }
  .bar input {
    width: var(--side-w);
    height: var(--mods-kinds-h);
    padding: 0 12px;
    font: inherit;
    font-size: var(--fs-control);
    color: var(--fg);
    background: var(--ui-field);
    border: 1px solid var(--line);
    border-radius: var(--r-nav);
  }
  .bar input::placeholder {
    color: var(--mute);
  }
  .count {
    font-variant-numeric: tabular-nums;
    opacity: 0.7;
  }
  .pills button {
    height: var(--mods-kinds-h);
    padding: 0 12px;
    white-space: nowrap;
    border-radius: var(--r-nav);
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    color: var(--mute);
    background: var(--surface-nav);
    box-shadow: inset 0 0 0 1px var(--line);
    transition:
      background-color var(--dur-button) ease,
      color var(--dur-button) ease;
  }
  .pills button:hover {
    color: var(--fg);
  }
  .pills button[aria-pressed='true'] {
    background: var(--cream);
    color: var(--ink);
  }
  .list,
  .side {
    position: absolute;
    top: calc(var(--page-content-top) + var(--mods-kinds-h) + 12px);
    bottom: var(--page-content-bottom);
    display: flex;
    flex-direction: column;
    gap: var(--side-gap);
    overflow-y: auto;
  }
  .list {
    left: var(--page-margin);
    right: calc(var(--page-margin) + var(--side-w) + var(--page-gap));
    scrollbar-gutter: stable;
  }
  .side {
    right: var(--page-margin);
    width: var(--side-w);
  }
  .side > :global(*),
  .list > * {
    flex: none;
  }
  .list section {
    padding: 12px 0 0;
    overflow: hidden;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  h3 {
    padding: 0 16px 8px;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
  .why {
    margin-top: -6px;
    padding: 0 16px 9px;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  ul {
    margin: 0;
    padding: 0;
  }
  .offer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px 10px 16px;
    border-radius: var(--r-panel);
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    box-shadow:
      inset 2px 0 0 var(--warn),
      var(--shadow-panel);
  }
  .offer p {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-control);
    line-height: 1.4;
  }
  .sheet {
    list-style: none;
  }
  .other {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 14px 9px 16px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    font-size: var(--fs-row);
  }
  .other.off .fname {
    opacity: 0.6;
  }
  .fname {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .fsize {
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .fname .fsize {
    display: block;
    line-height: 1.35;
  }
  .fname .trouble {
    color: var(--warn);
  }
  .empty {
    padding: 4px 2px;
    color: var(--mute);
    font-size: var(--fs-row);
  }
  .note {
    font-size: var(--fs-hint);
    line-height: 1.45;
    color: var(--mute);
  }
  .path {
    margin-top: 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-tiny);
    line-height: 1.4;
    color: var(--mute);
    word-break: break-all;
  }
  .refresh {
    margin-top: 8px;
    padding: 0;
    font-size: var(--fs-hint);
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .refresh:hover:not(:disabled) {
    color: var(--fg);
  }
  .refresh:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .list::-webkit-scrollbar,
  .side::-webkit-scrollbar {
    width: 8px;
  }
  .list::-webkit-scrollbar-thumb,
  .side::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
</style>
