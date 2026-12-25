<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import type { SaveSource } from '../../lib/backend/types'
  import { t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { pickSaves, saveDate, shownFolder, sourceName } from '../../lib/state/savesView'
  import Button from '../../lib/ui/Button.svelte'
  import FolderName from '../../lib/ui/FolderName.svelte'

  /** The first steps' saves: those found on this PC, the newest chosen, or none of them. */
  let {
    chosen = $bindable(null),
    active,
  }: {
    /** The saves folder Continue imports; null: none. */
    chosen?: string | null
    /** The steps before it are done. */
    active: boolean
  } = $props()

  const { saves, settings, dialogs, notices } = useStores()

  const paths = $derived(settings.config.paths)
  let searching = $state(true)
  /** The player chose, or said "none": what a search finds later changes nothing. */
  let touched = false
  /** Mandy holds saves already, and the player wants to see the others. */
  let changing = $state(false)
  /** Why the folder the player picked gives nothing. */
  let nothing = $state<string | null>(null)

  const own = $derived((saves.current?.slots ?? 0) > 0 ? saves.current : null)
  const listed = $derived(own === null || changing)
  const sources = $derived(saves.sources.filter((source) => !source.current))
  const refused = $derived(chosen !== null && saves.results[chosen]?.failed ? saves.results[chosen] : null)

  async function look(): Promise<void> {
    searching = true
    await saves.readCurrent()
    if (own === null || changing) await saves.find()
    searching = false
    // Their save comes with them unless they say otherwise: it is what they look for, and nothing of theirs is lost.
    if (!touched && own === null) chosen = sources[0]?.savesDir ?? null
  }

  // Again once the game's folder is known: some programs keep their saves in it.
  let mounted = false
  $effect(() => {
    void [paths.gameDir, paths.dataDir]
    if (mounted) untrack(() => void look())
  })
  onMount(() => {
    mounted = true
    void look()
  })

  function choose(folder: string | null): void {
    touched = true
    nothing = null
    chosen = folder
  }

  function change(): void {
    changing = true
    void look()
  }

  async function browse(): Promise<void> {
    const found = await pickSaves({
      saves,
      dialogs,
      notify: (notice) => void notices.push(notice),
      dataDir: paths.dataDir,
    })
    if (!found) return
    changing = true
    choose(found.picked)
    nothing = found.nothing
  }

  const about = (source: SaveSource): string =>
    [source.title, sourceName(source), tn('setup.saves.slots', source.slots), shownFolder(source.savesDir)]
      .filter(Boolean)
      .join('\n')
</script>

<div class="step" class:on={active && own === null} class:ok={own !== null} data-testid="first-run-saves">
  <span class="num">{own ? '✓' : 3}</span>
  <div>
    <div class="tt">{t('firstrun.saves.title')}</div>
    <div class="dd">
      {#if own}
        {t('setup.saves.current', { title: own.title ?? tn('setup.saves.slots', own.slots) })} · {saveDate(
          own.newest,
          false,
        )}
      {:else if sources.length > 0}
        {t('firstrun.saves.found')}
      {:else}
        {searching ? t('setup.saves.searching') : (saves.error ?? t('firstrun.saves.none'))}
      {/if}
    </div>
  </div>
  {#if own && !changing}
    <Button variant="ghost" small onclick={change}>{t('play.saves.change')}</Button>
  {:else}
    <Button variant="ghost" small onclick={() => void browse()}>{t('setup.saves.browse')}</Button>
  {/if}
</div>
{#if listed && sources.length > 0}
  <div class="list" role="radiogroup" aria-label={t('setup.saves.list')}>
    {#each sources as source (source.savesDir)}
      <label class="src" class:on={chosen === source.savesDir} title={about(source)}>
        <input
          type="radio"
          name="first-save"
          checked={chosen === source.savesDir}
          onchange={() => choose(source.savesDir)}
        />
        <span class="line">
          <b>{source.title || sourceName(source)}</b>
          <span class="end">{saveDate(source.newest, false)}</span>
        </span>
        <span class="line sub">
          <FolderName saves={source.savesDir} />
          <span class="end">{tn('setup.saves.slots', source.slots)}</span>
        </span>
      </label>
    {/each}
    <label class="src" class:on={chosen === null}>
      <input type="radio" name="first-save" checked={chosen === null} onchange={() => choose(null)} />
      <span class="line"><b>{own ? t('firstrun.saves.keep') : t('firstrun.saves.new')}</b></span>
    </label>
  </div>
{/if}
{#if nothing ?? refused?.text}<p class="dd bad" role="status">{nothing ?? refused?.text}</p>{/if}

<style>
  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0 -8px;
    /* Three saves and the last choice; more scroll on their own. */
    max-height: 184px;
    overflow-y: auto;
  }
  .list::-webkit-scrollbar {
    width: 8px;
  }
  .list::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .src {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 0 10px;
    padding: 6px 8px;
    border-radius: 6px;
    font-size: var(--fs-hint);
    color: var(--mute);
    cursor: pointer;
  }
  .src:hover {
    background: var(--ui-row-hover);
  }
  .src.on {
    background: var(--ui-hover);
  }
  .src input {
    margin: 3px 0 0;
    accent-color: var(--accent);
  }
  .line {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    min-width: 0;
    white-space: nowrap;
  }
  .sub {
    grid-column: 2;
  }
  b {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--fg);
    font-size: var(--fs-control);
    font-weight: var(--fw-label);
  }
  .end {
    flex: none;
  }
  .bad {
    margin-top: 6px;
  }
</style>
