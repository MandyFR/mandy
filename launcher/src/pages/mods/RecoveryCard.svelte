<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { CHANGE_TEXT } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'

  /** What to try when the game no longer starts, or ends by itself, with mods: from the mildest to the last. */
  const { mods, settings } = useStores()

  const recovery = $derived(mods.report?.recovery ?? null)
  const undo = $derived(mods.report?.history.undo ?? null)
  const disabled = $derived(mods.blocked !== null)
  const without = $derived(settings.config.launch.withoutMods)
  const good = $derived(recovery?.good ?? null)
  const same = $derived(good !== null && good.on.length + good.off.length === 0)

  /** What going back to the last good game does, and what it cannot. */
  const goodText = $derived.by((): string => {
    if (!good) return t('mods.recovery.good_none')
    const parts = [
      same ? t('mods.recovery.good_same') : '',
      good.on.length > 0 ? t('mods.recovery.good_on', { names: good.on.join(', ') }) : '',
      good.off.length > 0 ? t('mods.recovery.good_off', { names: good.off.join(', ') }) : '',
      good.gone.length > 0 ? t('mods.recovery.good_gone', { names: good.gone.join(', ') }) : '',
    ]
    return parts.filter(Boolean).join(' ')
  })
</script>

{#if recovery}
  <section aria-label={t('mods.nav.recovery')}>
    <h3>{t('mods.recovery.title')}</h3>
    <ul>
      <li>
        <span class="what">
          {t('mods.recovery.without')}
          <span class="how">{t('mods.recovery.without_body')}</span>
        </span>
        <Switch
          label={t('mods.recovery.without')}
          checked={without}
          onchange={(on) => {
            settings.setLaunch('withoutMods', on)
            void mods.failureSeen()
          }}
        />
      </li>
      <li>
        <span class="what" id="recovery-undo">
          {t('mods.recovery.undo')}
          <span class="how">
            {undo ? t(CHANGE_TEXT[undo.what], { name: undo.name }) : t('mods.recovery.undo_none')}
          </span>
        </span>
        <Button
          variant="ghost"
          small
          describedby="recovery-undo"
          disabled={disabled || undo === null}
          onclick={() => void mods.undo()}
        >
          {t('mods.undo.button')}
        </Button>
      </li>
      <li>
        <span class="what" id="recovery-last">
          {t('mods.recovery.last')}
          <span class="how">{recovery.last?.name ?? t('mods.recovery.last_none')}</span>
        </span>
        <Button
          variant="ghost"
          small
          describedby="recovery-last"
          disabled={disabled || recovery.last === null}
          onclick={() => void mods.toggle(recovery.last?.files ?? [], false)}
        >
          {t('mods.recovery.turn_off')}
        </Button>
      </li>
      <li>
        <span class="what" id="recovery-good">
          {t('mods.recovery.good')}
          <span class="how">{goodText}</span>
        </span>
        <Button
          variant="ghost"
          small
          describedby="recovery-good"
          disabled={disabled || good === null || same}
          onclick={() => void mods.backToGood()}
        >
          {t('mods.recovery.good_back')}
        </Button>
      </li>
    </ul>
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
  ul {
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 14px 10px 16px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    font-size: var(--fs-row);
  }
  .what {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .how {
    display: block;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
</style>
