<script lang="ts">
  import { onMount } from 'svelte'
  import { i18n, LOCALES, t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Card from './Card.svelte'
  import { messageOf } from '../../lib/util'

  const { saves, settings, dialogs, notices } = useStores()

  let searching = $state(true)

  onMount(() => {
    void saves.find().finally(() => (searching = false))
  })

  const when = (seconds: number): string =>
    seconds > 0
      ? new Intl.DateTimeFormat(LOCALES[i18n.lang], { dateStyle: 'medium', timeStyle: 'short' }).format(seconds * 1000)
      : t('setup.saves.unknown_date')

  async function browse(): Promise<void> {
    try {
      const folder = await dialogs.pickFolder(settings.config.paths.dataDir, t('setup.saves.browse'))
      if (folder) await saves.find(folder)
    } catch (error) {
      notices.push({
        tone: 'error',
        title: t('setup.saves.browse_failed'),
        body: messageOf(error),
      })
    }
  }
</script>

<Card title={t('setup.saves.title')}>
  <div class="saves">
    <p class="intro">{t('setup.saves.intro')}</p>
    {#each saves.sources as source (source.dataDir)}
      {@const result = saves.results[source.dataDir]}
      <div class="src">
        <div class="info">
          <b>{source.label}</b>
          <span>
            {tn('setup.saves.slots', source.slots)} · {t('setup.saves.newest', { when: when(source.newest) })}
          </span>
          <span class="path">{source.dataDir}</span>
          {#if result}<span class="res" class:failed={result.failed}>{result.text}</span>{/if}
        </div>
        <Button
          variant="primary"
          small
          disabled={saves.busy !== null}
          onclick={() => void saves.import(source.dataDir)}
        >
          {t('setup.saves.import')}
        </Button>
      </div>
    {:else}
      <p class="intro">{searching ? t('setup.saves.searching') : (saves.error ?? t('setup.saves.none'))}</p>
    {/each}
    <Button variant="ghost" small onclick={() => void browse()}>{t('setup.saves.browse')}</Button>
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
  .src {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    width: 100%;
  }
  .info {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .info b {
    color: var(--fg);
    font-size: var(--fs-control);
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--sub);
  }
  .res {
    color: var(--ok);
  }
  .res.failed {
    color: var(--bad);
  }
</style>
