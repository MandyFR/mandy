<script lang="ts">
  import { i18n, LOCALES, t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { advisedLabel } from '../../lib/state/recommended'
  import { currentName, modeLabel, presetLabel } from '../../lib/state/upscalingLabel'
  import { memoryFix, memoryView } from '../../lib/state/videoMemory'
  import Button from '../../lib/ui/Button.svelte'
  import { useTouch } from './saveContext'

  /**
   * How much of the card's memory the last game took, beside what Windows gave it, as the launcher read it in the game's
   * log. Numbers only for this card and these settings; after a game that asked for too much, one setting to lower.
   */
  const { stats, hardware, settings } = useStores()
  const touch = useTouch()

  const view = $derived(
    memoryView(stats.current?.videoMemory, hardware.current, settings.config, settings.values, settings.definitions),
  )
  const fix = $derived(
    view.kind === 'measured' && view.state === 'over'
      ? memoryFix(settings.config, settings.values, settings.definitions)
      : null,
  )
  const lowered = $derived(settings.undoable === 'memory')

  const gb = (mb: number): string =>
    new Intl.NumberFormat(LOCALES[i18n.lang], { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(mb / 1024)

  const text = $derived.by((): string => {
    if (lowered) return t('settings.memory.lowered')
    if (view.kind === 'measured') {
      if (view.state === 'ok') return t('settings.memory.last_game')
      return view.state === 'brief' ? t('settings.memory.brief') : t('settings.memory.over')
    }
    if (view.kind === 'other-card') return t('settings.memory.other_card')
    return view.kind === 'other-settings' ? t('settings.memory.other_settings') : t('settings.memory.none')
  })

  const action = $derived.by((): string | null => {
    switch (fix?.what) {
      case 'texture':
        return t('settings.memory.fix.texture', { value: advisedLabel('texture_detail', fix.value) })
      case 'frame-generation':
        return t('settings.memory.fix.frame_generation')
      case 'mode':
        return t('settings.memory.fix.go_to', {
          value: modeLabel(currentName(settings.values, hardware.current), fix.value),
        })
      case 'console':
        return t('settings.memory.fix.go_to', { value: presetLabel(fix.value) })
      default:
        return null
    }
  })

  function lower(): void {
    if (!fix) return
    settings.applyMemoryFix(fix.writes)
    touch()
  }

  function undo(): void {
    settings.undoChange()
    touch()
  }
</script>

<section class="card" aria-labelledby="memory-title" data-testid="memory-card" data-state={view.kind}>
  <div class="top">
    <h3 id="memory-title">{t('settings.memory.title')}</h3>
    {#if view.kind === 'measured'}
      <span class="n"><strong>{gb(view.usedMb)}</strong> / {gb(view.budgetMb)} {t('settings.unit.gb')}</span>
    {/if}
  </div>
  {#if view.kind === 'measured'}
    <div class="gauge" class:over={view.usedMb > view.budgetMb} aria-hidden="true">
      <i style:width="{Math.min(100, (view.usedMb / view.budgetMb) * 100)}%"></i>
    </div>
  {/if}
  <p>{text}</p>
  {#if lowered}
    <Button variant="ghost" small onclick={undo}>{t('settings.profile.undo')}</Button>
  {:else if action}
    <Button variant="primary" small onclick={lower}>{action}</Button>
  {:else if view.kind === 'measured' && view.state === 'over'}
    <p class="low">{t('settings.memory.lowest')}</p>
  {/if}
</section>

<style>
  .card {
    padding: 13px 16px 14px;
    border-radius: var(--r-panel);
    background: var(--surface-profile);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }
  h3 {
    font-size: var(--fs-button);
    font-weight: var(--fw-bold);
  }
  .n {
    white-space: nowrap;
    font-size: var(--fs-control);
    font-variant-numeric: tabular-nums;
    color: var(--mute);
  }
  strong {
    color: var(--fg);
    font-weight: var(--fw-bold);
  }
  .gauge {
    height: 5px;
    margin: 10px 0 1px;
    border-radius: 3px;
    background: var(--update-track);
    overflow: hidden;
  }
  .gauge i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--cream);
  }
  .gauge.over i {
    background: var(--warn);
  }
  p {
    margin-top: 6px;
    font-size: var(--fs-hint);
    line-height: 17px;
    color: var(--mute);
  }
  .card :global(.btn) {
    margin-top: 10px;
    max-width: 100%;
    height: auto;
    min-height: var(--button-h-small);
    padding-block: 5px;
    white-space: normal;
  }
</style>
