<script lang="ts">
  import type { ModStatus } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { describe, modRow } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'

  let {
    mod,
    working,
    progress,
    disabled,
    oninstall,
    onremove,
    onopen,
  }: {
    mod: ModStatus
    /** An install or a removal of this mod is running. */
    working: boolean
    /** How far its download is (0 to 1); null when not known. */
    progress: number | null
    /** Nothing can change in the mods folder now (the game runs, another change is on, no leonida.exe). */
    disabled: boolean
    oninstall: () => void
    onremove: () => void
    onopen: () => void
  } = $props()

  const row = $derived(modRow(mod))

  // Written out in full so that `pnpm i18n` sees every id.
  const PRIMARY: Record<NonNullable<typeof row.primary>, MessageId> = {
    install: 'mods.action.install',
    update: 'mods.action.update',
    repair: 'mods.action.repair',
  }
</script>

<li class="mod {row.tone}" data-mod={mod.id}>
  <div class="txt">
    <div class="tt">
      <span class="name">{mod.name}</span>
      <span class="ver">{mod.version}</span>
      <span class="by">{t('mods.by', { author: mod.author })}</span>
    </div>
    <p class="dd">{describe(mod.description, i18n.lang)}</p>
    <div class="meta">
      <span class="state">{t(row.state)}</span>
      {#if mod.state === 'update' && mod.installedVersion}
        <span>· {t('mods.installed_version', { version: mod.installedVersion })}</span>
      {/if}
      <span>· {formatBytes(mod.size)}</span>
      {#if mod.missingNeeds.length > 0}
        <span class="needs">· {t('mods.needs', { files: mod.missingNeeds.join(', ') })}</span>
      {/if}
    </div>
    {#if mod.state === 'changed' && mod.changed.length > 0}
      <div class="changed">{t('mods.changed_files', { files: mod.changed.join(', ') })}</div>
    {/if}
  </div>
  <div class="rt">
    {#if working && progress !== null}
      <span
        class="pbar"
        role="progressbar"
        aria-label={mod.name}
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={Math.round(progress * 100)}
      >
        <i style="transform: scaleX({progress.toFixed(3)})"></i>
      </span>
    {/if}
    {#if row.soon}
      <span class="soon">{t('mods.soon')}</span>
    {:else if row.primary}
      <Button variant="primary" small disabled={disabled || working} onclick={oninstall}>
        {working ? t('mods.working') : t(PRIMARY[row.primary])}
      </Button>
    {/if}
    {#if row.removable}
      <Button variant="ghost" small disabled={disabled || working} onclick={onremove}>
        {t('mods.action.remove')}
      </Button>
    {/if}
    <Button variant="ghost" small onclick={onopen}>{t('mods.action.page')}</Button>
  </div>
</li>

<style>
  .mod {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 4px 14px;
    padding: 9px 16px;
    border-top: 1px solid var(--line);
    list-style: none;
  }
  .tt {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 0 8px;
    font-size: var(--fs-row);
    line-height: 1.3;
  }
  .name {
    font-weight: var(--fw-label);
  }
  .ver,
  .by {
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .dd {
    margin-top: 2px;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--sub);
  }
  .meta,
  .changed {
    display: flex;
    flex-wrap: wrap;
    gap: 0 5px;
    margin-top: 3px;
    font-size: var(--fs-tiny);
    color: var(--mute);
    font-variant-numeric: tabular-nums;
  }
  .ok .state {
    color: var(--ok);
  }
  .warn .state,
  .needs,
  .changed {
    color: var(--warn);
  }
  .rt {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .soon {
    font-size: var(--fs-tiny);
    padding: 3px 8px;
    border-radius: var(--r-knob);
    color: var(--sub);
    box-shadow: inset 0 0 0 1px var(--line);
    white-space: nowrap;
  }
  .pbar {
    width: 80px;
    height: 4px;
    border-radius: var(--r-bar);
    background: var(--update-track);
    overflow: hidden;
  }
  .pbar i {
    display: block;
    height: 100%;
    background: var(--grad);
    transform-origin: 0 50%;
  }
</style>
