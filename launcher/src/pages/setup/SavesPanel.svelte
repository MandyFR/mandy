<script lang="ts">
  import { onMount } from 'svelte'
  import type { SaveSource } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { i18n, LOCALES, t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import FolderName from '../../lib/ui/FolderName.svelte'
  import { isDated, madeAt, pickSaves, saveDate, shortName, shownFolder, sourceName } from '../../lib/state/savesView'

  /** The saves found on this PC and the import of one: in PC SETUP's card, and in PLAY's drawer, which has the room for
   * more rows at a time and for the folder of each. */
  let { tall = false }: { tall?: boolean } = $props()

  const { saves, settings, dialogs, notices } = useStores()

  /** Copies in Mandy's own folder, which their name tells apart; the others are known by their folder. */
  const OF_MANDYS: ReadonlySet<SaveSource['kind']> = new Set(['mandyCopy', 'beforeOnline', 'beforeNative', 'setAside'])

  let searching = $state(true)
  /** The source the player chose (its saves folder): Import copies it. */
  let selected = $state<string | null>(null)
  const chosen = $derived(saves.sources.find((source) => source.savesDir === selected) ?? null)
  const result = $derived(selected === null ? undefined : saves.results[selected])

  /** "Use this folder" was pressed for this source: the card says what it does and asks once more. */
  let asked = $state<string | null>(null)
  const asking = $derived(asked !== null && asked === selected && !!chosen?.dataDir)

  /** The copies of Mandy's own saves shown at first, of each kind: the game keeps up to eighteen, an import every one. */
  const COPIES_SHOWN = 5
  /** Every copy is shown. */
  let every = $state(false)
  /** The older copies, which only show when asked for (the one chosen always does). */
  const older = $derived.by(() => {
    const made = (source: SaveSource): number => (isDated(source) ? madeAt(source) : source.copied || source.newest)
    const past = (['beforeOnline', 'beforeNative', 'mandyCopy', 'setAside'] as const).flatMap((kind) =>
      saves.sources
        .filter((source) => source.kind === kind)
        .sort((a, b) => made(b) - made(a))
        .slice(COPIES_SHOWN),
    )
    return new Set(past.filter((source) => source.savesDir !== selected).map((source) => source.savesDir))
  })
  /** The latest first, by the date each row shows. */
  const shown = $derived.by(() => {
    const date = (source: SaveSource): number => (isDated(source) ? madeAt(source) : source.newest)
    return saves.sources.filter((source) => every || !older.has(source.savesDir)).sort((a, b) => date(b) - date(a))
  })

  /** Why the folder the player picked gives nothing to import; null once another is picked, or a save is. */
  let nothing = $state<string | null>(null)

  onMount(() => {
    void saves.find().finally(() => (searching = false))
  })

  /** When a copy of before an online game was made, in words, "Mon, Dec 21, 9:30 PM", with its year once it is another one: all that tells two copies apart. */
  function madeWhen(source: SaveSource): string {
    const made = new Date(madeAt(source) * 1000)
    return new Intl.DateTimeFormat(LOCALES[i18n.lang], {
      weekday: 'short',
      day: 'numeric',
      month: 'short',
      ...(made.getFullYear() === new Date().getFullYear() ? {} : { year: 'numeric' }),
      hour: '2-digit',
      minute: '2-digit',
    }).format(made)
  }

  async function browse(): Promise<void> {
    const found = await pickSaves({
      saves,
      dialogs,
      notify: (notice) => void notices.push(notice),
      dataDir: settings.config.paths.dataDir,
    })
    if (!found) return
    selected = found.picked
    nothing = found.nothing
  }

  async function importChosen(): Promise<void> {
    if (!chosen) return
    await saves.import(chosen.savesDir)
    // Mandy's previous saves are now a copy that can be imported back: list it.
    await saves.find()
  }

  async function useChosen(): Promise<void> {
    if (!chosen) return
    asked = null
    await saves.use(chosen.savesDir)
    // The folder left is now one used before: list it.
    await saves.find()
  }
</script>

<div class="saves">
  {#if saves.current}
    {@const now = saves.current}
    <!-- The save Mandy loads now: its newest story save, named as in the list; green as PC SETUP's ✓. -->
    <p
      class="now"
      data-testid="saves-current"
      title={now.slots > 0
        ? `${now.title ?? tn('setup.saves.slots', now.slots)} · ${saveDate(now.newest, true)}`
        : undefined}
    >
      <span class="dot" aria-hidden="true"></span>
      {#if now.slots > 0}
        <span class="what">
          {t('setup.saves.current', { title: now.title ?? tn('setup.saves.slots', now.slots) })}
        </span><span class="when">&nbsp;· {saveDate(now.newest, false)}</span>
      {:else}
        <span class="what">{t('setup.saves.no_current')}</span>
      {/if}
    </p>
  {/if}
  <p class="intro">{t('setup.saves.intro')}</p>
  {#if saves.sources.length > 0}
    <div class="list" class:every class:tall role="radiogroup" aria-label={t('setup.saves.list')}>
      {#each shown as source (source.savesDir)}
        <label
          class="src"
          class:on={selected === source.savesDir}
          title={[
            source.title && source.auto ? `${source.title} (${t('setup.saves.auto_hint')})` : source.title,
            sourceName(source),
            tn('setup.saves.slots', source.slots),
            shownFolder(source.savesDir),
          ]
            .filter(Boolean)
            .join('\n')}
        >
          <input type="radio" name="save-source" value={source.savesDir} bind:group={selected} />
          <span class="info">
            <span class="head">
              <b class="name">
                {isDated(source) ? madeWhen(source) : source.title || sourceName(source)}
              </b>
              {#if source.current}<span class="tag">{t('setup.saves.current_tag')}</span>{/if}
            </span>
            {#if isDated(source)}
              <!-- Several of them hold the same chapter: the date is the name, the chapter comes after. -->
              <span class="where">
                {[
                  t(source.kind === 'beforeNative' ? 'setup.saves.native_copy' : 'setup.saves.online_copy'),
                  source.title,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </span>
            {:else}
              <span class="from">
                {#if tall && !OF_MANDYS.has(source.kind)}
                  <FolderName saves={source.savesDir} />
                {:else}
                  <span class="where">{source.title ? shortName(source) : shownFolder(source.savesDir)}</span>
                {/if}<span class="when">&nbsp;· {saveDate(source.newest, true)}</span>
              </span>
            {/if}
          </span>
          {#if source.bytes > 0}<span class="auto">{formatBytes(source.bytes)}</span>{/if}
          {#if source.auto}
            <!-- An autosave: the game's "(Auto)" is off the title and said here, quietly, on the row's right. -->
            <span class="auto" title={t('setup.saves.auto_hint')}>{t('setup.saves.auto_tag')}</span>
          {/if}
        </label>
      {/each}
    </div>
    {#if older.size > 0}
      <button type="button" class="older" aria-expanded={every} onclick={() => (every = !every)}>
        {every ? t('setup.saves.fewer') : tn('setup.saves.older', older.size)}
      </button>
    {/if}
  {:else}
    <p class="intro">{searching ? t('setup.saves.searching') : (saves.error ?? t('setup.saves.none'))}</p>
  {/if}
  {#if asking}
    <!-- Another data folder: its saves and its game settings, nothing copied. -->
    <div class="ask" role="note" data-testid="saves-use">
      <p>
        {t('setup.saves.use_confirm', { folder: chosen?.dataDir ?? '', from: settings.config.paths.dataDir })}
      </p>
      <div class="actions">
        <Button variant="primary" small disabled={saves.busy !== null || saves.locked} onclick={() => void useChosen()}>
          {t('setup.saves.use')}
        </Button>
        <Button variant="ghost" small onclick={() => (asked = null)}>{t('setup.files.cancel')}</Button>
      </div>
    </div>
  {:else}
    <div class="actions">
      <Button
        variant="primary"
        small
        disabled={chosen === null || saves.busy !== null || saves.locked}
        onclick={() => void importChosen()}
      >
        {t('setup.saves.import')}
      </Button>
      {#if chosen?.dataDir}
        <Button variant="ghost" small disabled={saves.busy !== null || saves.locked} onclick={() => (asked = selected)}>
          {t('setup.saves.use')}
        </Button>
      {/if}
      <Button variant="ghost" small onclick={() => void browse()}>{t('setup.saves.browse')}</Button>
    </div>
  {/if}
  {#if nothing && selected === null}<p class="res failed" role="status">{nothing}</p>{/if}
  {#if chosen?.kind === 'setAside'}<p class="intro">{t('setup.saves.one_only')}</p>{/if}
  {#if saves.locked && chosen}<p class="intro">{t('setup.saves.locked')}</p>{/if}
  {#if result}<span class="res" class:failed={result.failed}>{result.text}</span>{/if}
</div>

<style>
  .saves {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-start;
    /* Every text here may name a folder: a path has no space to break at. */
    overflow-wrap: anywhere;
  }
  .intro {
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  /* The save in use: one line, its title shortening before its date. */
  .now {
    display: flex;
    align-items: center;
    width: 100%;
    min-width: 0;
    font-size: var(--fs-hint);
    color: var(--ok);
    white-space: nowrap;
  }
  .dot {
    flex: none;
    margin-right: 6px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ok);
  }
  .what {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .head .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tag {
    flex: none;
    padding: 0 5px;
    border-radius: 4px;
    font-size: 10.5px;
    line-height: 15px;
    color: var(--ok);
    box-shadow: inset 0 0 0 1px var(--ok);
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    /* Two rows and a half (a row is about 63 px): a longer list scrolls on its own, the half row says so, and Import
       stays in view under This PC at 1040 x 700. */
    max-height: 158px;
    overflow-y: auto;
  }
  .list.every {
    max-height: 300px;
  }
  .list.tall {
    max-height: 340px;
  }
  .list::-webkit-scrollbar {
    width: 8px;
  }
  .list::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .older {
    padding: 0;
    font-size: var(--fs-hint);
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .older:hover {
    color: var(--fg);
  }
  .src {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    width: 100%;
    padding: 5px 6px;
    border-radius: 6px;
    cursor: pointer;
  }
  .src:hover {
    background: var(--ui-row-hover);
  }
  .src.on {
    background: var(--ui-hover);
  }
  .auto {
    flex: none;
    margin: 2px 0 0 auto;
    font-size: 10.5px;
    line-height: 15px;
    color: var(--mute);
  }
  .src input {
    flex: none;
    margin: 3px 0 0;
  }
  .info {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .info > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .info b {
    color: var(--fg);
    font-size: var(--fs-control);
  }
  .name {
    color: var(--fg);
  }
  /* The source's folder shortens before its date, which always shows. */
  .from {
    display: flex;
    min-width: 0;
  }
  .where {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .when {
    flex: none;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .ask {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    padding: 8px 10px;
    border-radius: 6px;
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .res {
    font-size: var(--fs-hint);
    color: var(--ok);
  }
  .res.failed {
    color: var(--bad);
  }
</style>
