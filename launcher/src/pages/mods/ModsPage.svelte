<script lang="ts">
  import { onMount, tick } from 'svelte'
  import type { ModKind, ModStatus } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import {
    KIND_LABEL,
    chainShare,
    comesWith,
    dependantsOf,
    kindsOf,
    lackOf,
    modsSummary,
    namesOf,
    shelve,
    type ModShelf,
  } from '../../lib/state/modsView'
  import Switch from '../../lib/ui/Switch.svelte'
  import PageTitle from '../PageTitle.svelte'
  import Card from '../setup/Card.svelte'
  import ModCard from './ModCard.svelte'
  import ModRow from './ModRow.svelte'
  import ProfilesCard from './ProfilesCard.svelte'

  const { mods, motion } = useStores()

  /** The kind the player looks for; null shows every one. */
  let kind = $state<ModKind | null>(null)
  /** The mod whose card is shown, once the player chose one. */
  let chosen = $state<string | null>(null)
  /** The question a mod's card asks before the change: nobody here tried it, or others stop working without it. */
  let ask = $state<{ id: string; what: 'install' | 'remove' } | null>(null)
  /** The mod whose card's button is pointed at: its row's button opened the card, and the next press is there. */
  let pointed = $state<string | null>(null)
  let list = $state<HTMLElement>()
  let side = $state<HTMLElement>()

  const all = $derived(mods.report?.mods ?? [])
  const kinds = $derived(kindsOf(all))
  const shelves = $derived(shelve(all, kind))
  const shown = $derived([...shelves.here, ...shelves.ready, ...shelves.untried, ...shelves.waiting])
  /** The first one stands in until one is chosen, and when a filter hides the one that was. */
  const current = $derived(shown.find((mod) => mod.id === chosen) ?? shown[0] ?? null)
  const others = $derived(kind === null ? (mods.report?.others ?? []) : [])
  const summary = $derived(modsSummary(all))
  const blocked = $derived(mods.blocked)

  /** A profile keeps which mods are on: there is nothing to keep before the first one, nor a card to read. */
  const profiles = $derived(mods.report?.profiles)
  const profilesUseful = $derived(
    mods.report !== null &&
      (!profiles ||
        profiles.pending ||
        profiles.active !== 'Default' ||
        profiles.saved.length > 0 ||
        summary.installed > 0 ||
        (mods.report?.others.length ?? 0) > 0),
  )

  // Written out in full so that `pnpm i18n` sees every id.
  const SHELF: Record<ModShelf, MessageId> = {
    here: 'mods.section.here',
    ready: 'mods.section.ready',
    untried: 'mods.section.untried',
    waiting: 'mods.section.waiting',
  }
  const SHELF_BODY: Partial<Record<ModShelf, MessageId>> = {
    untried: 'mods.section.untried_body',
    waiting: 'mods.section.waiting_body',
  }

  const cardOf = (): HTMLElement | null => side?.querySelector<HTMLElement>('[data-testid="mod-card"]') ?? null
  const rowOf = (id: string): HTMLButtonElement | null =>
    list?.querySelector<HTMLButtonElement>(`[data-mod="${id}"] button`) ?? null

  /** Shows the card of `mod`. Chosen from the keyboard, the card takes the focus: its buttons are the next ones. */
  async function choose(mod: ModStatus, keyboard: boolean): Promise<void> {
    chosen = mod.id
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

  /** The button that was pressed left with the change (its mod went to another shelf): the keyboard stays on the mod. */
  async function keepFocus(id: string, onCard: boolean): Promise<void> {
    await tick()
    if (document.activeElement && document.activeElement !== document.body) return
    if (onCard) cardOf()?.focus()
    else rowOf(id)?.focus()
  }

  /** Runs a change of `mod`, its card shown, and keeps the keyboard where it was. */
  async function during(mod: ModStatus, change: () => Promise<unknown>): Promise<void> {
    const onCard = side?.contains(document.activeElement) ?? false
    chosen = mod.id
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

  onMount(() => {
    void mods.refresh()
  })
</script>

{#snippet shelf(id: ModShelf, items: ModStatus[])}
  {#if items.length > 0}
    <section aria-label={t(SHELF[id])}>
      <h3>{t(SHELF[id])}</h3>
      {#if SHELF_BODY[id]}<p class="why">{t(SHELF_BODY[id])}</p>{/if}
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
            onselect={(keyboard) => void choose(mod, keyboard)}
            oninstall={() => void fromRow(mod)}
            onmend={() => void mend(mod)}
            ontoggle={(on) => void mods.toggle(mod.files, on)}
          />
        {/each}
      </ul>
    </section>
  {/if}
{/snippet}

<div class="mods">
  <div class="head">
    <PageTitle text={t('mods.title')} animate={motion.animate} />
    <p class="sum" class:warn={blocked === 'running'} data-testid="mods-summary" aria-live="polite">
      {#if blocked === 'no-exe'}
        {t('mods.summary.no_exe')}
      {:else if blocked === 'running'}
        {t('mods.blocked.running')}
      {:else if mods.report}
        {t('mods.summary.counts', summary)}
      {/if}
    </p>
  </div>

  {#if kinds.length > 1}
    <div class="kinds" role="group" aria-label={t('mods.filter.label')}>
      <button type="button" aria-pressed={kind === null} onclick={() => (kind = null)}>{t('mods.filter.all')}</button>
      {#each kinds as id (id)}
        <button type="button" aria-pressed={kind === id} onclick={() => (kind = id)}>{t(KIND_LABEL[id])}</button>
      {/each}
    </div>
  {/if}

  <div class="list" aria-busy={mods.loading} bind:this={list}>
    {@render shelf('here', shelves.here)}
    {#if others.length > 0}
      <section aria-label={t('mods.others.title')}>
        <h3>{t('mods.others.title')}</h3>
        <ul>
          {#each others as file (file.name + String(file.enabled))}
            <li class="other" class:off={!file.enabled}>
              <span class="fname">{file.name}</span>
              <span class="fsize">
                {file.conflict
                  ? t('mods.others.conflict')
                  : file.enabled
                    ? formatBytes(file.size)
                    : `${formatBytes(file.size)} · ${t('mods.state.off')}`}
              </span>
              <Switch
                label={t('mods.switch', { name: file.name })}
                checked={file.enabled}
                disabled={blocked !== null || file.conflict}
                onchange={(on) => void mods.toggle([file.name], on)}
              />
            </li>
          {/each}
        </ul>
      </section>
    {/if}
    {@render shelf('ready', shelves.ready)}
    {@render shelf('untried', shelves.untried)}
    {@render shelf('waiting', shelves.waiting)}
    {#if all.length === 0}
      <p class="empty">{mods.loading ? t('mods.loading') : t('mods.empty')}</p>
    {/if}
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
          oncancel={() => void cancel()}
          onopen={() => void mods.openPage(mod.id)}
          oncheck={() => void mods.checkRelease(mod.id)}
        />
      </div>
    {/if}
    {#if profilesUseful}<ProfilesCard />{/if}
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
  .kinds {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-content-top);
    display: flex;
    gap: 6px;
  }
  .kinds button {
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
  .kinds button:hover {
    color: var(--fg);
  }
  .kinds button[aria-pressed='true'] {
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
