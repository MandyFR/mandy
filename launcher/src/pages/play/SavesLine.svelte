<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { saveDate } from '../../lib/state/savesView'
  import Lnk from './Lnk.svelte'

  /** Under the summary of the settings: the save the game goes on with, and the way to the others. Always there. */
  let { onopen }: { onopen: () => void } = $props()

  const { saves } = useStores()

  const own = $derived(saves.current)
  /** Mandy has none, and other programs left some. */
  const elsewhere = $derived(own?.slots === 0 && saves.sources.length > 0)
</script>

<div class="line" data-testid="saves-line">
  {#if own && own.slots > 0}
    <span class="what">
      <span class="title">{t('play.saves.own', { title: own.title ?? tn('setup.saves.slots', own.slots) })}</span><span>
        &nbsp;· {saveDate(own.newest, false)}
      </span>
    </span>
    <Lnk onclick={onopen}>{t('play.saves.change')}</Lnk>
  {:else if elsewhere}
    <span class="what found">{t('play.saves.found')}</span>
    <Lnk onclick={onopen}>{t('setup.saves.import')}</Lnk>
  {:else}
    <span class="what">{t(own ? 'play.saves.none' : 'play.saves.title')}</span>
    <Lnk onclick={onopen}>{t('setup.saves.import')}</Lnk>
  {/if}
</div>

<style>
  .line {
    min-height: 18px;
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .what {
    display: flex;
    align-items: center;
    min-width: 0;
    white-space: nowrap;
  }
  .title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* The dot of the line over PLAY: something of the player's waits here. */
  .found::before {
    content: '';
    flex: none;
    width: 7px;
    height: 7px;
    margin-right: 8px;
    border-radius: var(--r-round);
    background: var(--accent);
  }
</style>
