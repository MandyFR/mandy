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
    <div class="band">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M12 2.6 22.6 21H1.4Z" />
        <path class="mark" d="M12 9.2v5.6M12 17.6v.4" />
      </svg>
      <span>{t('notice.discord_moved.alert')}</span>
    </div>
    <div class="inner">
      <h2 id="discord-moved-title">{t('notice.discord_moved.title')}</h2>
      <div id="discord-moved-body">
        <p class="lead">{t('notice.discord_moved.body')}</p>
        <p>{t('notice.discord_moved.safety')}</p>
      </div>
      <div class="acts">
        <Button variant="ghost" onclick={close}>{t('notice.discord_moved.got_it')}</Button>
        <Button variant="primary" onclick={() => void join()}>{t('notice.discord_moved.join')}</Button>
      </div>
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
    background: rgb(6 4 6 / 0.82);
    animation: veil-in var(--dur-update-move) ease both;
  }
  .card {
    width: min(600px, calc(100% - 48px));
    overflow: hidden;
    border-radius: 14px;
    background: var(--surface-update);
    box-shadow:
      0 0 0 2px var(--warn),
      0 0 90px -10px var(--diag-line),
      0 40px 90px -20px rgb(0 0 0 / 0.9);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .band {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 13px 28px;
    background: var(--warn);
    color: var(--badge-ink);
    font-size: 16px;
    font-weight: var(--fw-heavy);
  }
  .band svg {
    width: 24px;
    height: 24px;
    flex: none;
    fill: var(--badge-ink);
    stroke: var(--badge-ink);
    stroke-width: 1.6;
    stroke-linejoin: round;
  }
  .band .mark {
    fill: none;
    stroke: var(--warn);
    stroke-width: 2.4;
    stroke-linecap: round;
  }
  .inner {
    padding: 26px 28px 24px;
  }
  h2 {
    margin: 0 0 14px;
    font-size: 28px;
    line-height: 1.12;
    font-weight: var(--fw-heavy);
    letter-spacing: var(--tracking-headline);
  }
  p {
    margin: 0;
    font-size: 15.5px;
    line-height: 1.5;
    color: var(--mute);
  }
  .lead {
    color: var(--fg);
    font-weight: var(--fw-semi);
  }
  p + p {
    margin-top: 12px;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    justify-content: flex-end;
    margin-top: 24px;
  }
  @keyframes veil-in {
    from {
      opacity: 0;
    }
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-10px) scale(0.97);
    }
  }
</style>
