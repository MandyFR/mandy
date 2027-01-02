<script lang="ts">
  import type { ModStatus } from '../../lib/backend/types'
  import { i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { describe, modRow, type ModLack } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import SettingsToggle from './SettingsToggle.svelte'
  import { KIND_ICON } from './kindIcons'

  /** One mod in the list: what it is in a few words, and the one thing to do with it. The rest is on the card beside. */
  let {
    mod,
    plus,
    both,
    lack,
    mendable,
    selected,
    working,
    progress,
    disabled,
    settings,
    onselect,
    oninstall,
    onmend,
    ontoggle,
    onsettings,
  }: {
    mod: ModStatus
    /** The names of what an install brings with it; empty when it comes alone. */
    plus: string
    /** Its button installs those too, at once. */
    both: boolean
    /** The mod is there and does nothing: what it runs on is missing, or off. */
    lack: ModLack | null
    /** The launcher can put that right. */
    mendable: boolean
    /** Its card is the one shown. */
    selected: boolean
    /** An install or a removal of this mod is running. */
    working: boolean
    /** How far its download is (0 to 1); null when not known. */
    progress: number | null
    /** Nothing can change in the mods folder now (the game runs, another change is on, no leonida.exe). */
    disabled: boolean
    /** Whether its settings are shown below; null for a mod without any. */
    settings: boolean | null
    /** `keyboard`: chosen with Enter or Space, not with the mouse. */
    onselect: (keyboard: boolean) => void
    oninstall: () => void
    /** Installs, or turns on, what the mod runs on. */
    onmend: () => void
    ontoggle: (on: boolean) => void
    onsettings: () => void
  } = $props()

  const row = $derived(modRow(mod))

  // Written out in full so that `pnpm i18n` sees every id.
  const PRIMARY: Record<NonNullable<typeof row.primary>, MessageId> = {
    install: 'mods.action.install',
    update: 'mods.action.update',
    repair: 'mods.action.repair',
  }
</script>

<li class="mod" class:selected class:off={mod.off} data-mod={mod.id}>
  <!-- Moving over the list with Tab chooses nothing: the card beside stays the one that was asked for. -->
  <button
    type="button"
    class="open"
    aria-pressed={selected}
    onclick={(event: MouseEvent) => onselect(event.detail === 0)}
  >
    <svg class="ic" viewBox="0 0 20 20" aria-hidden="true"><path d={KIND_ICON[mod.kind]} /></svg>
    <span class="txt">
      <span class="tt">
        <span class="name">{mod.name}</span>
        {#if mod.tried}
          <span class="tried" title={t('mods.tried.title', { version: mod.tried })}>{t('mods.tried')}</span>
        {/if}
      </span>
      <span class="pitch">{describe(mod.pitch, i18n.lang)}</span>
      {#if plus && row.primary === 'install'}<span class="state">{t('mods.plus', { name: plus })}</span>{/if}
      {#if lack}
        <span class="state warn">
          {t(lack.how === 'off' ? 'mods.broken.off' : 'mods.broken.missing', { name: lack.names })}
        </span>
      {:else if mod.withdrawn || mod.off || row.tone === 'warn' || mod.state === 'byHand'}
        <span class="state" class:warn={row.tone === 'warn' && !mod.off}>
          {t(mod.off ? 'mods.state.off' : mod.withdrawn ? 'mods.state.withdrawn' : row.state)}
        </span>
      {/if}
    </span>
  </button>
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
    {#if lack && mendable}
      <Button variant="primary" small disabled={disabled || working} onclick={onmend}>
        {working
          ? t('mods.working')
          : t(lack.how === 'off' ? 'mods.action.turn_on' : 'mods.action.install_other', { name: lack.names })}
      </Button>
    {:else if row.primary}
      <Button variant="primary" small disabled={disabled || working} onclick={oninstall}>
        {working ? t('mods.working') : both ? t('mods.action.install_with', { name: plus }) : t(PRIMARY[row.primary])}
      </Button>
    {/if}
    {#if settings !== null}
      <SettingsToggle name={mod.name} open={settings} onclick={onsettings} />
    {/if}
    {#if mod.files.length > 0}
      <Switch label={t('mods.switch', { name: mod.name })} checked={!mod.off} {disabled} onchange={ontoggle} />
    {/if}
  </div>
</li>

<style>
  .mod {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 12px;
    padding-right: 14px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    transition: background-color var(--dur-button) ease;
  }
  .mod:hover {
    background: var(--ui-row-hover);
  }
  .mod.selected {
    background: var(--ui-hover);
  }
  .selected::before {
    content: '';
    position: absolute;
    left: 0;
    top: 11px;
    bottom: 11px;
    width: 2px;
    border-radius: 2px;
    background: var(--cream);
  }
  .open {
    min-width: 0;
    display: grid;
    grid-template-columns: 34px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    padding: 8px 0 8px 14px;
    text-align: left;
  }
  .open:focus-visible {
    outline-offset: -2px;
  }
  .ic {
    width: 34px;
    height: 34px;
    padding: 7px;
    border-radius: var(--r-callout);
    background: var(--ui-field);
    stroke: var(--mute);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    fill: none;
  }
  .selected .ic {
    stroke: var(--fg);
  }
  .txt,
  .pitch,
  .state {
    display: block;
    min-width: 0;
  }
  .off .ic,
  .off .txt {
    opacity: 0.6;
  }
  .tt {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 0 9px;
    line-height: 1.35;
  }
  .name {
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .tried {
    font-size: var(--fs-badge);
    font-weight: var(--fw-semi);
    color: var(--ok);
  }
  .pitch {
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
  .state {
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
  .state.warn {
    color: var(--warn);
  }
  .rt {
    display: flex;
    align-items: center;
    gap: 9px;
  }
  .pbar {
    width: 64px;
    height: 4px;
    border-radius: var(--r-bar);
    background: var(--update-track);
    overflow: hidden;
  }
  .pbar i {
    display: block;
    height: 100%;
    background: var(--accent);
    transform-origin: 0 50%;
  }
</style>
