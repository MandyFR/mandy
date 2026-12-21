<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { messageOf } from '../lib/util'

  /**
   * Says once that Mandy's Discord has changed: "Join" opens the new one in the browser and leaves the window there;
   * "Got it" or Escape closes it, saved in config.json (`discordMovedSeen`), so it does not come back. Tab stays inside.
   */
  const { settings, commands, notices } = useStores()

  let card = $state<HTMLElement>()

  onMount(() => {
    const before = document.activeElement
    card?.querySelector<HTMLButtonElement>('.btn.primary')?.focus()
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true })
    }
  })

  function close(): void {
    settings.markDiscordMovedSeen()
  }

  async function join(): Promise<void> {
    try {
      await commands.openLink('discord')
    } catch (error) {
      notices.push({ tone: 'error', title: t('setup.help.discord_failed'), body: messageOf(error) })
    }
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return
    if (event.key === 'Escape') {
      event.preventDefault()
      close()
    } else if (event.key === 'Tab') {
      const buttons = [...(card?.querySelectorAll('button') ?? [])]
      const at = buttons.findIndex((button) => button === document.activeElement)
      const next = event.shiftKey ? (at <= 0 ? buttons.length - 1 : at - 1) : (at + 1) % buttons.length
      event.preventDefault()
      buttons[next]?.focus()
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="veil" data-testid="discord-moved-prompt">
  <div
    class="card"
    role="dialog"
    aria-modal="true"
    aria-labelledby="discord-moved-title"
    aria-describedby="discord-moved-body"
    bind:this={card}
  >
    <b id="discord-moved-title">{t('notice.discord_moved.title')}</b>
    <div id="discord-moved-body">
      <p>{t('notice.discord_moved.body')}</p>
      <p>{t('notice.discord_moved.safety')}</p>
    </div>
    <div class="acts">
      <Button variant="ghost" small onclick={close}>{t('notice.discord_moved.got_it')}</Button>
      <Button variant="primary" small onclick={() => void join()}>{t('notice.discord_moved.join')}</Button>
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
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin-bottom: 3px;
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
