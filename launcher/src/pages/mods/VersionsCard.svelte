<script lang="ts">
  import { formatAgo, formatBytes } from '../../lib/i18n/format'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  /** The version each mod had before its last update, and what keeping them takes on the disk. */
  const { mods } = useStores()

  const history = $derived(mods.report?.history ?? null)
  const disabled = $derived(mods.blocked !== null)
  /** Emptying is asked about once: nothing brings it back. */
  let asking = $state(false)

  async function clear(): Promise<void> {
    asking = false
    await mods.clearHistory()
  }
</script>

{#if history}
  <section aria-label={t('mods.versions.title')}>
    <h3>{t('mods.versions.title')}</h3>
    <p class="why">{t('mods.versions.body')}</p>
    {#if history.versions.length > 0}
      <ul>
        {#each history.versions as one (one.id)}
          <li>
            <span class="what" id="version-{one.id}">
              {one.name}
              <span class="when">
                {one.version || t('mods.versions.unknown')} · {t('mods.versions.replaced', { when: formatAgo(one.at) })}
              </span>
            </span>
            <Button
              variant="ghost"
              small
              describedby="version-{one.id}"
              {disabled}
              onclick={() => void mods.goBack(one.id, one.name)}
            >
              {t('mods.versions.back')}
            </Button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="why">{t('mods.versions.none')}</p>
    {/if}
    {#if history.bytes > 0}
      <div class="kept">
        <p id="mods-kept">
          {asking
            ? t('mods.kept.ask')
            : t('mods.kept.size', { size: formatBytes(history.bytes), most: formatBytes(history.most) })}
        </p>
        {#if asking}
          <Button variant="ghost" small onclick={() => (asking = false)}>{t('mods.ask.no')}</Button>
          <Button variant="danger" small describedby="mods-kept" {disabled} onclick={() => void clear()}>
            {t('mods.kept.clear')}
          </Button>
        {:else}
          <Button variant="ghost" small describedby="mods-kept" {disabled} onclick={() => (asking = true)}>
            {t('mods.kept.clear')}
          </Button>
        {/if}
      </div>
    {/if}
  </section>
{/if}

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
  .why + .why {
    margin-top: 0;
    color: var(--sub);
  }
  ul {
    margin: 0;
    padding: 0;
  }
  li,
  .kept {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 14px 9px 16px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    font-size: var(--fs-row);
  }
  .what,
  .kept p {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .when {
    display: block;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
  .kept p {
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
</style>
