<script lang="ts">
  import { onMount } from 'svelte'
  import type { SaveSource } from '../../lib/backend/types'
  import { i18n, LOCALES, t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Card from './Card.svelte'
  import { messageOf } from '../../lib/util'

  const { saves, settings, dialogs, notices } = useStores()

  let searching = $state(true)
  /** The source the player chose (its saves folder): Import copies it. */
  let selected = $state<string | null>(null)
  const chosen = $derived(saves.sources.find((source) => source.savesDir === selected) ?? null)
  const result = $derived(selected === null ? undefined : saves.results[selected])

  let box = $state<HTMLElement>()

  onMount(() => {
    // Opened from the start's notice: the card comes into view (it is near the top, a small window may still hide it).
    if (saves.takeReveal()) box?.closest('section')?.scrollIntoView?.({ block: 'nearest' })
    void saves.find().finally(() => (searching = false))
  })

  const format = (seconds: number, time: boolean): string =>
    seconds > 0
      ? new Intl.DateTimeFormat(LOCALES[i18n.lang], {
          day: '2-digit',
          month: '2-digit',
          year: '2-digit',
          ...(time ? { hour: '2-digit', minute: '2-digit' } : {}),
        }).format(seconds * 1000)
      : t('setup.saves.unknown_date')

  /** The source's name: an install by its own, a copy by its date, a folder by its name as it is on the disk. */
  function name(source: SaveSource): string {
    switch (source.kind) {
      case 'mandy15':
        return 'Mandy 1.5'
      case 'mandy2':
        return 'Mandy 2'
      case 'mandyCopy':
        return t('setup.saves.copy', { when: format(source.copied, false) })
      case 'vodka':
        return t('setup.saves.other_port')
      default:
        return source.label
    }
  }

  /** A found folder's name as a row shows it: its last part (`Leonida-beta\\data-dada` shows `data-dada`), which tells
   * two sources of one parent apart; the whole name stays in the row's tooltip. */
  function shortName(source: SaveSource): string {
    const whole = name(source)
    return source.kind === 'mandy15' ||
      source.kind === 'mandy2' ||
      source.kind === 'mandyCopy' ||
      source.kind === 'vodka'
      ? whole
      : (whole.split(/[\\/]/).filter(Boolean).pop() ?? whole)
  }

  /** The folder shown under a source: its data folder (the saves folder itself for a copy). */
  const shownFolder = (saves: string): string => saves.replace(/[\\/]7952987A[\\/]saves$/i, '')

  async function browse(): Promise<void> {
    try {
      const folder = await dialogs.pickFolder(settings.config.paths.dataDir, t('setup.saves.browse'))
      if (!folder) return
      await saves.find(folder)
      const picked = saves.sources.find((source) => source.kind === 'chosen')
      if (picked) selected = picked.savesDir
    } catch (error) {
      notices.push({
        tone: 'error',
        title: t('setup.saves.browse_failed'),
        body: messageOf(error),
      })
    }
  }

  async function importChosen(): Promise<void> {
    if (!chosen) return
    await saves.import(chosen.savesDir)
    // Mandy's previous saves are now a copy that can be imported back: list it.
    await saves.find()
  }
</script>

<Card title={t('setup.saves.title')}>
  <div class="saves" bind:this={box}>
    {#if saves.current}
      {@const now = saves.current}
      <!-- The save Mandy loads now: its newest story save, named as in the list; green as PC SETUP's ✓. -->
      <p
        class="now"
        data-testid="saves-current"
        title={now.slots > 0
          ? `${now.title ?? tn('setup.saves.slots', now.slots)} · ${format(now.newest, true)}`
          : undefined}
      >
        <span class="dot" aria-hidden="true"></span>
        {#if now.slots > 0}
          <span class="what">
            {t('setup.saves.current', { title: now.title ?? tn('setup.saves.slots', now.slots) })}
          </span><span class="when">&nbsp;· {format(now.newest, false)}</span>
        {:else}
          <span class="what">{t('setup.saves.no_current')}</span>
        {/if}
      </p>
    {/if}
    <p class="intro">{t('setup.saves.intro')}</p>
    {#if saves.sources.length > 0}
      <div class="list" role="radiogroup" aria-label={t('setup.saves.list')}>
        {#each saves.sources as source (source.savesDir)}
          <label
            class="src"
            class:on={selected === source.savesDir}
            title={[
              source.title && source.auto ? `${source.title} (${t('setup.saves.auto_hint')})` : source.title,
              name(source),
              tn('setup.saves.slots', source.slots),
              shownFolder(source.savesDir),
            ]
              .filter(Boolean)
              .join('\n')}
          >
            <input type="radio" name="save-source" value={source.savesDir} bind:group={selected} />
            <span class="info">
              <span class="head">
                <b class="name">{source.title || name(source)}</b>
                {#if source.current}<span class="tag">{t('setup.saves.current_tag')}</span>{/if}
              </span>
              <span class="from">
                <span class="where">{source.title ? shortName(source) : shownFolder(source.savesDir)}</span><span
                  class="when"
                >
                  &nbsp;· {format(source.newest, true)}
                </span>
              </span>
            </span>
            {#if source.auto}
              <!-- An autosave: the game's "(Auto)" is off the title and said here, quietly, on the row's right. -->
              <span class="auto" title={t('setup.saves.auto_hint')}>{t('setup.saves.auto_tag')}</span>
            {/if}
          </label>
        {/each}
      </div>
    {:else}
      <p class="intro">{searching ? t('setup.saves.searching') : (saves.error ?? t('setup.saves.none'))}</p>
    {/if}
    <div class="actions">
      <Button
        variant="primary"
        small
        disabled={chosen === null || saves.busy !== null}
        onclick={() => void importChosen()}
      >
        {t('setup.saves.import')}
      </Button>
      <Button variant="ghost" small onclick={() => void browse()}>{t('setup.saves.browse')}</Button>
    </div>
    {#if result}<span class="res" class:failed={result.failed}>{result.text}</span>{/if}
  </div>
</Card>

<style>
  .saves {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-start;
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
  .res {
    font-size: var(--fs-hint);
    color: var(--ok);
  }
  .res.failed {
    color: var(--bad);
  }
</style>
