<script lang="ts">
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'
  import ModChanges from './ModChanges.svelte'

  /** Before an update, or a repair, of a mod of the catalogue: which files change. It is downloaded and checked already. */
  const { mods } = useStores()

  const preview = $derived(mods.preview)
  const shown = (names: string[]): { to: string }[] => names.map((to) => ({ to }))
</script>

{#if preview}
  {@const { mod, changes } = preview}
  <div class="veil" data-testid="mod-update">
    <div
      class="card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mod-update-title"
      aria-describedby="mod-update-body"
      use:modal={() => mods.answer(false)}
    >
      <b id="mod-update-title">{mod.name}</b>
      <p id="mod-update-body">
        {mod.state === 'update'
          ? t('mods.changes.update', { old: mod.installedVersion ?? '', version: mod.version })
          : t('mods.changes.repair', { version: mod.version })}
      </p>
      <ModChanges
        added={shown(changes.added)}
        replaced={shown(changes.replaced)}
        kept={shown(changes.kept)}
        removed={shown(changes.removed)}
      />
      <div class="acts">
        <Button variant="ghost" small onclick={() => mods.answer(false)}>{t('mods.ask.no')}</Button>
        <Button variant="primary" small onclick={() => mods.answer(true)}>
          {mod.state === 'update' ? t('mods.action.update') : t('mods.action.repair')}
        </Button>
      </div>
    </div>
  </div>
{/if}

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 11;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.35);
  }
  .card {
    width: 430px;
    max-height: calc(100% - 48px);
    padding: var(--update-card-pad);
    overflow-y: auto;
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  b {
    display: block;
    margin-bottom: 3px;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    overflow-wrap: anywhere;
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .acts {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
