<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /**
   * An ASRock BC-250 was found, and its driver cannot draw the game: whether to install one that can, and what that risks. Asked once by itself; the row
   * in PC Setup asks it again. Nothing is downloaded before a yes.
   */
  const { setup } = useStores()

  let card = $state<HTMLElement>()

  const no = (): void => void setup.answerDriver(false)

  // (Not on the yes, where `modal` puts it: a key pressed too soon installs nothing.)
  onMount(() => {
    card?.querySelector<HTMLButtonElement>('.btn.ghost')?.focus()
  })
</script>

<div class="veil" data-testid="driver-prompt">
  <div
    class="card"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="driver-title"
    aria-describedby="driver-body driver-risk"
    bind:this={card}
    use:modal={no}
  >
    <b id="driver-title">{t('driver.ask.title')}</b>
    <p id="driver-body">{t('driver.ask.body', { page: t('nav.setup') })}</p>
    <p id="driver-risk" class="risk">{t('driver.ask.risk', { page: t('nav.setup') })}</p>
    <div class="acts">
      <Button variant="ghost" small onclick={no}>{t('driver.ask.no')}</Button>
      <Button variant="primary" small onclick={() => void setup.answerDriver(true)}>{t('driver.ask.yes')}</Button>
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
  .risk {
    margin-top: 8px;
    color: var(--warn);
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
