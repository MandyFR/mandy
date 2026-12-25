<script lang="ts">
  import type { TeamMessage, Texts } from '../lib/backend/types'
  import { i18n, LOCALES, t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'
  import { messageOf } from '../lib/util'

  /**
   * The team's message to every player (docs/launcher-message.md), shown once: its button opens the page it names in the
   * browser and leaves the window there; "Got it" or Escape closes it, and its id is kept (`messagesSeen`). What it says
   * is written as text only: nothing in the file is ever read as HTML.
   */
  let { message }: { message: TeamMessage } = $props()

  const stores = useStores()

  const inLanguage = (texts: Texts): string => texts[i18n.lang] ?? texts.en ?? ''

  const paragraphs = $derived(
    inLanguage(message.text)
      .split('\n')
      .filter((line) => line.trim() !== ''),
  )
  const from = $derived(
    message.date === null
      ? t('message.from')
      : t('message.from_date', {
          // The day of the file, which is a day in UTC.
          date: new Intl.DateTimeFormat(LOCALES[i18n.lang], { day: 'numeric', month: 'long', timeZone: 'UTC' }).format(
            message.date * 1000,
          ),
        }),
  )
  /** Where the button goes, for the player to see before pressing it. */
  const address = $derived(message.button?.url.replace(/^https:\/\//, '') ?? '')

  function close(): void {
    stores.message.close()
  }

  async function open(url: string): Promise<void> {
    try {
      await stores.commands.openMessageLink(url)
    } catch (error) {
      stores.notices.push({ tone: 'error', title: t('top.page_failed'), body: messageOf(error) })
    }
  }
</script>

<div class="veil" data-testid="team-message">
  <div
    class="card"
    role="dialog"
    aria-modal="true"
    aria-labelledby="message-title"
    aria-describedby="message-body"
    use:modal={close}
  >
    <span class="from">{from}</span>
    <b id="message-title">{inLanguage(message.title)}</b>
    <div id="message-body">
      {#each paragraphs as paragraph, i (i)}<p>{paragraph}</p>{/each}
    </div>
    {#if message.button}<span class="address">{address}</span>{/if}
    <div class="acts">
      {#if message.button}
        {@const { label, url } = message.button}
        <Button variant="ghost" small onclick={close}>{t('message.got_it')}</Button>
        <Button variant="primary" small onclick={() => void open(url)}>{inLanguage(label)}</Button>
      {:else}
        <Button variant="primary" small onclick={close}>{t('message.got_it')}</Button>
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
    background: rgb(0 0 0 / 0.35);
  }
  .card {
    width: var(--update-card-w);
    max-height: calc(100% - 40px);
    overflow: auto;
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
    overflow-wrap: anywhere;
  }
  .from,
  .address {
    display: block;
    font-size: var(--fs-small);
    color: var(--sub);
  }
  .address {
    margin-top: 10px;
  }
  b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin: 2px 0 3px;
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  p + p {
    margin-top: 8px;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 14px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
