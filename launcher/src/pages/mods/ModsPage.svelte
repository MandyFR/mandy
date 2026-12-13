<script lang="ts">
  import { onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { KIND_LABEL, groupMods, modsSummary, progressShare } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'
  import PageTitle from '../PageTitle.svelte'
  import Card from '../setup/Card.svelte'
  import ModRow from './ModRow.svelte'

  const { mods, motion } = useStores()

  const all = $derived(mods.report?.mods ?? [])
  const groups = $derived(groupMods(all))
  const summary = $derived(modsSummary(all))
  const blocked = $derived(mods.blocked)

  onMount(() => {
    void mods.refresh()
  })
</script>

<div class="mods">
  <div class="head">
    <div class="txt2">
      <PageTitle text={t('mods.title')} animate={motion.animate} />
      <p class="sum" data-testid="mods-summary" aria-live="polite">
        {#if blocked === 'no-exe'}
          {t('mods.summary.no_exe')}
        {:else if mods.report}
          {t('mods.summary.counts', { installed: summary.installed, available: summary.available, soon: summary.soon })}
        {/if}
      </p>
    </div>
    <div class="act">
      <Button variant="ghost" disabled={mods.loading || blocked === 'no-exe'} onclick={() => void mods.refresh()}>
        {t('mods.refresh')}
      </Button>
    </div>
  </div>

  <div class="panel list" aria-busy={mods.loading}>
    {#each groups as group (group.kind)}
      <section aria-label={t(KIND_LABEL[group.kind])}>
        <h3>{t(KIND_LABEL[group.kind])}</h3>
        <ul>
          {#each group.mods as mod (mod.id)}
            <ModRow
              {mod}
              working={mods.working === mod.id}
              progress={progressShare(mods.progress, mod.id)}
              disabled={blocked !== null}
              oninstall={() => void mods.install(mod.id)}
              onremove={() => void mods.remove(mod.id)}
              onopen={() => void mods.openPage(mod.id)}
            />
          {/each}
        </ul>
      </section>
    {:else}
      <p class="empty">{mods.loading ? t('mods.loading') : t('mods.empty')}</p>
    {/each}
  </div>

  <div class="side">
    <Card title={t('mods.warning.title')}>
      <p class="note">{t('mods.warning.body')}</p>
      <p class="note">{t('mods.warning.checked')}</p>
    </Card>
    <Card title={t('mods.folder.title')}>
      {#if mods.report}
        <p class="path" data-testid="mods-folder">{mods.report.folder}</p>
      {/if}
      <p class="note">{t('mods.folder.body')}</p>
      {#if blocked === 'running'}
        <p class="note warn">{t('mods.blocked.running')}</p>
      {/if}
    </Card>
  </div>
</div>

<style>
  .mods {
    position: absolute;
    inset: 0;
  }
  .head {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-head-top);
    display: flex;
    align-items: flex-end;
    gap: 20px;
  }
  .txt2 {
    flex: 1;
    min-width: 0;
  }
  .sum {
    color: var(--mute);
    margin-top: 9px;
    font-size: 13.5px;
    min-height: 1.45em;
    font-variant-numeric: tabular-nums;
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .list {
    position: absolute;
    left: var(--page-margin);
    top: var(--page-content-top);
    width: var(--checks-w);
    bottom: var(--page-content-bottom);
    padding: 4px 0 8px;
    overflow: auto;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  h3 {
    padding: 12px 16px 6px;
    font-size: var(--fs-section);
    font-weight: var(--fw-label);
    font-stretch: var(--stretch-mid);
    letter-spacing: var(--tracking-section);
    text-transform: uppercase;
    color: var(--sub);
  }
  ul {
    margin: 0;
    padding: 0;
  }
  .empty {
    padding: 16px;
    color: var(--mute);
    font-size: var(--fs-hint);
  }
  .side {
    position: absolute;
    right: var(--page-margin);
    top: var(--page-content-top);
    width: var(--side-w);
    bottom: var(--page-content-bottom);
    display: flex;
    flex-direction: column;
    gap: var(--side-gap);
    overflow-y: auto;
  }
  .side > :global(*) {
    flex: none;
  }
  .note {
    font-size: var(--fs-hint);
    line-height: 1.45;
    color: var(--sub);
  }
  .note + .note {
    margin-top: 6px;
  }
  .note.warn {
    color: var(--warn);
  }
  .path {
    margin-bottom: 6px;
    font-family: var(--font-mono);
    font-size: var(--fs-tiny);
    color: var(--fg);
    word-break: break-all;
  }
  .list::-webkit-scrollbar,
  .side::-webkit-scrollbar {
    width: 8px;
  }
  .list::-webkit-scrollbar-thumb,
  .side::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
</style>
