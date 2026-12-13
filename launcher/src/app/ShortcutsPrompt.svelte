<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import { createShortcuts } from '../lib/state/shortcuts'
  import Button from '../lib/ui/Button.svelte'

  /**
   * The first start's question: make the Desktop and Start menu shortcuts? Either answer is saved in config.json
   * (`shortcutsAsked`), so the card goes and does not come back; Yes then makes them (a failure is a notice).
   */
  const { settings, commands, notices } = useStores()

  let card = $state<HTMLElement>()

  onMount(() => {
    card?.querySelector<HTMLButtonElement>('.btn.primary')?.focus()
  })

  function no(): void {
    settings.markShortcutsAsked()
  }

  function yes(): void {
    settings.markShortcutsAsked()
    void createShortcuts(commands, (notice) => void notices.push(notice))
  }
</script>

<div class="veil" data-testid="shortcuts-prompt">
  <div class="card" role="dialog" aria-modal="true" aria-labelledby="shortcuts-title" bind:this={card}>
    <b id="shortcuts-title">{t('shortcuts.ask.title')}</b>
    <p>{t('shortcuts.ask.body')}</p>
    <div class="acts">
      <Button variant="ghost" small onclick={no}>{t('shortcuts.ask.no')}</Button>
      <Button variant="primary" small onclick={yes}>{t('shortcuts.ask.yes')}</Button>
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
