<script lang="ts">
  import { onMount } from 'svelte'
  import { formatBytes } from '../../lib/i18n/format'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  /** The sources of mods the player adds. There is none before, and none is proposed. */
  const { mods, modSources } = useStores()

  let address = $state('')
  const offers = $derived(modSources.offers)
  const disabled = $derived(modSources.busy)

  async function add(): Promise<void> {
    if (address.trim() !== '' && (await modSources.add(address))) address = ''
  }

  onMount(() => {
    void modSources.load()
  })
</script>

<section aria-label={t('mods.sources.title')}>
  <h3>{t('mods.sources.title')}</h3>
  <p class="why" id="sources-why">{t('mods.sources.body')}</p>
  <form
    onsubmit={(event) => {
      event.preventDefault()
      void add()
    }}
  >
    <input
      type="text"
      inputmode="url"
      maxlength="500"
      autocomplete="off"
      spellcheck="false"
      aria-label={t('mods.sources.address')}
      aria-describedby="sources-why"
      placeholder="example.com/mods.json"
      bind:value={address}
    />
    <Button variant="ghost" small disabled={disabled || address.trim() === ''} onclick={() => void add()}>
      {t('mods.sources.add')}
    </Button>
  </form>
  {#if disabled && modSources.fetching === null}<p class="why" role="status">{t('mods.sources.asking')}</p>{/if}
  {#if modSources.list.length > 0}
    <ul>
      {#each modSources.list as source, n (source.url)}
        {@const shown = modSources.open === source.url}
        <li>
          <span class="what" id="source-{n}">{source.name}<span class="how">{source.url}</span></span>
          <Button
            variant="ghost"
            small
            describedby="source-{n}"
            {disabled}
            onclick={() => (shown ? modSources.close() : void modSources.show(source))}
          >
            {shown ? t('mods.sources.hide') : t('mods.sources.show')}
          </Button>
          <Button
            variant="ghost"
            small
            describedby="source-{n}"
            {disabled}
            onclick={() => void modSources.remove(source)}
          >
            {t('mods.action.remove')}
          </Button>
        </li>
        {#if shown}
          <li class="inside">
            {#if offers.length === 0}
              <p class="why">{t('mods.sources.empty')}</p>
            {:else}
              <ul aria-label={source.name}>
                {#each offers as offer, at (offer.id)}
                  {@const fetching = modSources.fetching === offer.id}
                  {@const progress = fetching ? modSources.progress : null}
                  <li>
                    <span class="what" id="offer-{n}-{at}">
                      {offer.title}
                      <span class="how">
                        {[offer.author, offer.version, offer.date, offer.file?.size ? formatBytes(offer.file.size) : '']
                          .filter(Boolean)
                          .join(' · ')}
                      </span>
                      {#if offer.summary}<span class="how">{offer.summary}</span>{/if}
                    </span>
                    {#if offer.page}
                      <Button
                        variant="ghost"
                        small
                        describedby="offer-{n}-{at}"
                        onclick={() => void modSources.openPage(offer)}
                      >
                        {t('mods.sources.page')}
                      </Button>
                    {/if}
                    {#if offer.file}
                      <Button
                        variant="ghost"
                        small
                        describedby="offer-{n}-{at}"
                        disabled={disabled || mods.blocked !== null}
                        onclick={() => void modSources.take(offer)}
                      >
                        {#if fetching}
                          {progress?.total
                            ? `${Math.floor((progress.bytes / progress.total) * 100)} %`
                            : t('mods.working')}
                        {:else}
                          {t('mods.sources.download')}
                        {/if}
                      </Button>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </li>
        {/if}
      {/each}
    </ul>
  {/if}
</section>

<style>
  section {
    padding: 12px 0 0;
    overflow: hidden;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  h3 {
    padding: 0 16px 2px;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
  .why {
    padding: 0 16px 9px;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  form {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 14px 12px 16px;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 10px;
    font: inherit;
    font-size: var(--fs-hint);
    color: var(--fg);
    background: var(--ui-field);
    border: 1px solid var(--line);
    border-radius: var(--r-bar);
  }
  ul {
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 14px 9px 16px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    font-size: var(--fs-row);
  }
  .inside {
    display: block;
    max-height: 380px;
    padding: 0 0 0 14px;
    overflow-y: auto;
    background: var(--ui-field);
  }
  .inside .why {
    padding-top: 9px;
  }
  .what {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .how {
    display: block;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
</style>
