<script lang="ts">
  import { onDestroy } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { useTouch } from './saveContext'

  /** How long the first click keeps the button armed. */
  const ARM_MS = 5000

  /** Under the tabs: every option back to its default (a second click confirms it), then the way back. */
  let { changed }: { /** Some option is not at its default. */ changed: boolean } = $props()

  const { settings } = useStores()
  const touch = useTouch()

  let armed = $state(false)
  let timer: ReturnType<typeof setTimeout> | undefined

  onDestroy(() => clearTimeout(timer))

  function reset(): void {
    clearTimeout(timer)
    armed = !armed
    if (armed) {
      timer = setTimeout(() => (armed = false), ARM_MS)
      return
    }
    touch()
    void settings.resetAll()
  }

  function undo(): void {
    touch()
    void settings.undoReset()
  }
</script>

{#if changed}
  <button type="button" class:armed title={t('settings.reset_all.hint')} onclick={reset}>
    {t(armed ? 'settings.reset_all.confirm' : 'settings.reset_all')}
  </button>
{/if}
{#if settings.canUndoReset}
  <button type="button" title={t('settings.reset_all.undo_hint')} onclick={undo}>{t('settings.reset_all.undo')}</button>
{/if}

<style>
  button {
    display: block;
    margin: 12px 0 0 14px;
    padding: 0;
    text-align: left;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  button:hover {
    color: var(--fg);
  }
  .armed,
  .armed:hover {
    color: var(--bad);
  }
</style>
