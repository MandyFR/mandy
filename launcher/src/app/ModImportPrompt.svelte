<script lang="ts">
  import type { ModRefusal, ModRefusalWhy } from '../lib/backend/types'
  import { formatBytes } from '../lib/i18n/format'
  import { t, type MessageId } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /**
   * A mod the player brings from elsewhere: what is in it and where it goes, before anything is written; or why it
   * cannot go in.
   */
  const { modImport } = useStores()

  // Written out in full so that `pnpm i18n` sees every id.
  const WHY: Record<ModRefusalWhy, MessageId> = {
    several: 'mods.import.no.several',
    archive: 'mods.import.no.archive',
    damaged: 'mods.import.no.damaged',
    password: 'mods.import.no.password',
    program: 'mods.import.no.program',
    installer: 'mods.import.no.installer',
    nested: 'mods.import.no.nested',
    nothing: 'mods.import.no.nothing',
    path: 'mods.import.no.path',
    link: 'mods.import.no.link',
    bomb: 'mods.import.no.bomb',
    tooBig: 'mods.import.no.too_big',
    twice: 'mods.import.no.twice',
    notLoadable: 'mods.import.no.not_loadable',
    luaManifest: 'mods.import.no.lua_manifest',
    mandy: 'mods.import.no.mandy',
    mandyFile: 'mods.import.no.mandy_file',
    windowsFile: 'mods.import.no.windows_file',
    otherMod: 'mods.import.no.other_mod',
    byHand: 'mods.import.no.by_hand',
    inTheWay: 'mods.import.no.in_the_way',
    alreadyThere: 'mods.import.no.already_there',
    host: 'mods.import.no.host',
    hostOff: 'mods.import.no.host_off',
  }

  const state = $derived(modImport.state)
  const look = $derived(state.kind === 'asked' || state.kind === 'importing' ? state.look : null)
  const kept = $derived(look?.files.filter((file) => file.change === 'kept').map((file) => file.to) ?? [])
  const added = $derived(look?.files.filter((file) => file.change !== 'kept') ?? [])
  const total = $derived(added.reduce((sum, file) => sum + file.size, 0))

  function reason(refusal: ModRefusal): string {
    const id = refusal.why === 'host' && refusal.listed ? 'mods.import.no.host_listed' : WHY[refusal.why]
    return t(id, { file: refusal.file, owner: refusal.owner ?? '', name: refusal.listed?.name ?? '' })
  }
</script>

{#if state.kind === 'over'}
  <div class="veil drop" data-testid="mod-drop"><b>{t('mods.import.drop')}</b></div>
{:else if state.kind === 'looking'}
  <div class="veil" data-testid="mod-import">
    <div class="card" role="status">
      <b>{t('mods.import.looking')}</b>
      <p>{t('mods.import.looking_body')}</p>
    </div>
  </div>
{:else if state.kind === 'refused'}
  {@const { refusal } = state}
  <div class="veil" data-testid="mod-import">
    <div
      class="card"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="mod-import-title"
      aria-describedby="mod-import-body"
      use:modal={() => modImport.close()}
    >
      <b id="mod-import-title">{t('mods.import.refused')}</b>
      <p id="mod-import-body">{reason(refusal)}</p>
      <div class="acts">
        {#if refusal.listed}
          {@const listed = refusal.listed}
          <Button variant="ghost" small onclick={() => modImport.close()}>{t('mods.import.close')}</Button>
          <Button variant="primary" small onclick={() => modImport.see(listed)}>
            {t('mods.import.see', { name: listed.name })}
          </Button>
        {:else}
          <Button variant="primary" small onclick={() => modImport.close()}>{t('mods.import.close')}</Button>
        {/if}
      </div>
    </div>
  </div>
{:else if look}
  <div class="veil" data-testid="mod-import">
    <div
      class="card look"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mod-import-title"
      aria-describedby="mod-import-body"
      use:modal={() => modImport.close()}
    >
      <b id="mod-import-title">{look.name}</b>
      <p class="made">
        {[look.version, t('mods.import.from', { file: look.from }), formatBytes(total)].filter(Boolean).join(' · ')}
      </p>
      <p id="mod-import-body" class="warning">{t('mods.import.warning')}</p>
      <h4 id="mod-import-files">{t('mods.import.files')}</h4>
      <!-- A long list scrolls: the keyboard has to reach it for that. -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <ul tabindex="0" aria-labelledby="mod-import-files">
        {#each added as file (file.to)}
          <li><span class="to">{file.to}</span><span class="size">{formatBytes(file.size)}</span></li>
        {/each}
      </ul>
      <p class="where"><span>{t('mods.import.where')}</span> <span class="path">{look.folder}</span></p>
      {#if look.replaces}
        <p>
          {look.replaces.version
            ? t('mods.import.replaces_version', { version: look.replaces.version })
            : t('mods.import.replaces')}
        </p>
      {/if}
      {#if kept.length > 0}<p>{t('mods.import.keeps', { files: kept.join(', ') })}</p>{/if}
      {#if look.left.length > 0}<p class="left">{t('mods.import.left', { files: look.left.join(', ') })}</p>{/if}
      {#if look.listed}<p>{t('mods.import.listed', { name: look.listed.name })}</p>{/if}
      {#if state.kind === 'importing'}
        <p role="status">{t('mods.working')}</p>
      {:else}
        <div class="acts">
          <!-- Nobody checked it: what Enter presses is "Cancel". -->
          <Button variant="primary" small onclick={() => modImport.close()}>{t('mods.ask.no')}</Button>
          <Button variant="ghost" small describedby="mod-import-body" onclick={() => void modImport.import()}>
            {t('mods.import.yes')}
          </Button>
        </div>
      {/if}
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
  .drop {
    background: rgb(0 0 0 / 0.7);
    font-size: var(--fs-card-title);
    pointer-events: none;
  }
  .card {
    width: var(--update-card-w);
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .look {
    width: 430px;
    max-height: calc(100% - 48px);
    overflow-y: auto;
  }
  .card b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin-bottom: 3px;
    overflow-wrap: anywhere;
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  p + p {
    margin-top: 8px;
  }
  .made {
    font-size: var(--fs-hint);
    font-variant-numeric: tabular-nums;
  }
  .look .warning {
    padding-left: 10px;
    border-left: 2px solid var(--warn);
    color: var(--fg);
  }
  h4 {
    margin: 12px 0 4px;
    font-size: var(--fs-hint);
    font-weight: var(--fw-semi);
    color: var(--mute);
  }
  ul {
    max-height: 132px;
    margin: 0;
    padding: 0 10px;
    overflow-y: auto;
    border-radius: var(--r-callout);
    background: var(--ui-field);
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    list-style: none;
    font-size: var(--fs-hint);
  }
  li + li {
    border-top: 1px solid var(--row-line);
  }
  .to {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .size {
    flex: none;
    color: var(--mute);
    font-variant-numeric: tabular-nums;
  }
  .where {
    margin-top: 8px;
    font-size: var(--fs-hint);
  }
  .path {
    font-family: var(--font-mono);
    font-size: var(--fs-tiny);
  }
  .left {
    max-height: 60px;
    overflow-y: auto;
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
