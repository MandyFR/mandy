<script lang="ts">
  import { i18n, t } from '../lib/i18n/index.svelte'
  import type { News } from '../lib/news'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'
  import { messageOf, onLinux } from '../lib/util'

  /** What a version brings, in a few lines: by itself after an update, or from "What's new" in the top bar. */
  let {
    news,
    updated,
    onclose,
  }: {
    news: News
    /** The launcher was just updated to it. */
    updated: boolean
    onclose: () => void
  } = $props()

  const { commands, notices, liveCount, givenZip } = useStores()

  const text = $derived(news.texts[i18n.lang])
  const items = $derived(text.items.filter((item) => item.needs !== 'liveCount' || liveCount))

  /** The older versions, shown under the version in the top bar. */
  function goBack(): void {
    onclose()
    void givenZip.offerOlder()
  }

  async function all(): Promise<void> {
    try {
      await commands.openLink('release-notes')
    } catch (error) {
      notices.push({ tone: 'error', title: t('top.page_failed'), body: messageOf(error) })
    }
  }
</script>

<div class="veil" data-testid="news">
  <div class="card" role="dialog" aria-modal="true" aria-labelledby="news-title" use:modal={onclose}>
    <span class="v">{t(updated ? 'news.updated' : 'news.version', { version: news.version })}</span>
    <h2 id="news-title">{text.title}</h2>
    <p>{text.lead}</p>
    <dl>
      {#each items as item (item.name)}
        <div>
          <dt>{item.name}</dt>
          <dd>{item.text}</dd>
        </div>
      {/each}
    </dl>
    <div class="acts">
      <Button variant="primary" onclick={onclose}>{t('news.close')}</Button>
      <Button variant="ghost" onclick={() => void all()}>{t('news.all')}</Button>
      {#if updated && !onLinux()}
        <Button variant="ghost" onclick={goBack}>{t('update.older')}</Button>
      {/if}
    </div>
  </div>
</div>

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 10;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.55);
  }
  .card {
    width: var(--news-w);
    max-height: calc(100% - 40px);
    overflow: auto;
    padding: 28px 32px;
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .v {
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    color: var(--sub);
  }
  h2 {
    margin-top: 4px;
    font-size: var(--fs-drawer-title);
    font-weight: var(--fw-heavy);
    font-stretch: var(--stretch-wide);
    line-height: 1.15;
  }
  p {
    margin-top: 8px;
    font-size: var(--fs-base);
    color: var(--mute);
  }
  dl {
    margin: 18px 0 20px;
  }
  dl div {
    display: grid;
    grid-template-columns: 150px 1fr;
    gap: 14px;
    padding: 8px 0;
    border-top: 1px solid var(--row-line);
    font-size: var(--fs-row);
    line-height: 1.4;
  }
  dt {
    font-weight: var(--fw-bold);
  }
  dd {
    margin: 0;
    color: var(--mute);
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
