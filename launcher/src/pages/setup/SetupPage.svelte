<script lang="ts">
  import { onMount } from 'svelte'
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import { autoInstallIds, optionalAndMissing, runtimeNeeded } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import { DRIVER_CHECK } from '../../lib/state/setup.svelte'
  import {
    checkRows,
    fixableCount,
    groupChecks,
    setupSummary,
    type CheckRowModel,
    type CheckTopic,
  } from '../../lib/state/setupView'
  import Button from '../../lib/ui/Button.svelte'
  import PageTitle from '../PageTitle.svelte'
  import CheckRow from './CheckRow.svelte'
  import GameFilesCard from './GameFilesCard.svelte'
  import HelpCard from './HelpCard.svelte'
  import SavesCard from './SavesCard.svelte'
  import ThisPc from './ThisPc.svelte'
  import { copyText, messageOf } from '../../lib/util'

  const {
    setup,
    run,
    prepare,
    engine,
    stats,
    runtimes,
    motion,
    settings,
    notices,
    hardware,
    profileActive,
    recommend,
  } = useStores()

  /**
   * An install just ended with a package this card uses still missing (or, after an install by id, still not verified):
   * the row then offers to pick the files. A package the card does not use is not counted (`runtimeNeeded`, the rule of
   * the row, the count, the badge and the PLAY line).
   */
  let installFailed = $state(false)

  const rows = $derived(
    checkRows({
      checks: setup.checks,
      fixProgress: setup.fixProgress,
      run: run.state,
      prepare: prepare.state,
      native: engine.native,
      stats: stats.current,
      packages: runtimes.packages,
      installFailed,
      runtimeProgress: runtimes.progress,
      hardware: hardware.current,
    }),
  )
  const summary = $derived(setupSummary(rows))
  const groups = $derived(groupChecks(rows))
  /** Something is to fix, or the last run failed: the player came for help. */
  const trouble = $derived(summary.toFix > 0 || run.state.kind === 'failed')

  // Written out in full so that `pnpm i18n` sees every id.
  const TOPIC: Record<CheckTopic, MessageId> = {
    card: 'setup.group.card',
    windows: 'setup.group.windows',
    game: 'setup.group.game',
  }
  const fixable = $derived(fixableCount(rows))
  // The PC checks always include the graphics card: an empty list means they have not run (yet, or they failed).
  const checked = $derived(setup.checks.length > 0)
  const waiting = $derived(setup.loading && !checked)
  const runIdle = $derived(run.state.kind === 'ready' || run.state.kind === 'failed')

  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })

  /** The folder of leonida.exe, where the runtime packages live (what `runtimes.openFolder` falls back to). */
  const root = $derived(settings.config.paths.leonidaExe.replace(/[\\/][^\\/]+$/, ''))

  async function copyRoot(): Promise<void> {
    if (!root) return
    try {
      await copyText(root)
      notices.push({ tone: 'info', title: t('setup.runtimes.copied') })
    } catch (error) {
      notices.push({
        tone: 'error',
        title: t('setup.runtimes.copy_failed'),
        body: messageOf(error),
      })
    }
  }

  function recheck(): void {
    void setup.recheck()
    // An install in progress is the one to say what is on disk: a status read now would race it with a stale answer.
    if (!runtimes.busy) void runtimes.refresh()
  }

  type Action = NonNullable<CheckRowModel['action']>

  async function act(row: CheckRowModel, action: Action): Promise<void> {
    switch (action.kind) {
      case 'fix':
        if (row.id === DRIVER_CHECK) {
          setup.askDriver()
          return
        }
        // Never rejects: the answer stays on the row (setup.results).
        await setup.fix(row.id)
        return
      case 'stop-fix':
        await setup.stopFix()
        return
      case 'compile':
        await run.prepare()
        return
      case 'install-runtimes':
        installFailed = false
        await runtimes.install(null)
        installFailed = autoInstallIds(runtimes.packages, hardware.current).length > 0
        return
      case 'reinstall-runtimes':
        installFailed = false
        await runtimes.installMany(action.ids)
        installFailed = runtimes.packages.some(
          (p) => runtimeNeeded(p.id, hardware.current) && !optionalAndMissing(p) && p.status !== 'Verified',
        )
        return
      case 'import-runtime':
        await runtimes.importFiles(action.id)
        return
    }
  }

  /** The buttons of a row wait while something that would collide with them runs. */
  function waits(action: Action | null): boolean {
    if (action?.kind === 'stop-fix') return setup.stopping
    if (setup.busy !== null) return true
    if (
      action?.kind === 'install-runtimes' ||
      action?.kind === 'reinstall-runtimes' ||
      action?.kind === 'import-runtime'
    )
      return runtimes.busy
    // A run waits while runtime packages install or an NVIDIA profile run is active (the backend refuses it then), and
    // while a recommend answer writes the settings file: PLAY does the same.
    if (action?.kind === 'compile') return !runIdle || runtimes.busy || profileActive.current || recommend.busy
    return false
  }
</script>

<div class="setup">
  <div class="head">
    <div class="txt2">
      <PageTitle text={t('setup.title')} animate={motion.animate} />
      <p class="sum" class:ok={checked && summary.ok === summary.total} data-testid="setup-summary" aria-live="polite">
        {#if waiting}
          <!-- Nothing to claim while the first run is going. -->
        {:else if !checked}
          {t('setup.summary.unknown')}
        {:else if summary.toFix > 0 || summary.toDo > 0}
          <!-- A row still at work (an install, a compile) is neither fine nor to fix. What to fix stands out (mockup);
               a compile to run (Shaders not compiled yet, a new driver) is to do, after it. -->
          {t('setup.summary.partial', { ok: summary.ok, total: summary.total })}
          {#if summary.toFix > 0}
            · <b>{t('setup.summary.to_fix', { bad: summary.toFix })}</b>
          {/if}
          {#if summary.toDo > 0}
            · {t('setup.summary.to_do', { n: summary.toDo })}
          {/if}
        {:else}
          {summary.ok === summary.total
            ? t('setup.summary.all_ok', { total: summary.total })
            : t('setup.summary.partial', { ok: summary.ok, total: summary.total })}
        {/if}
      </p>
    </div>
    <div class="act">
      <Button variant="ghost" disabled={setup.loading} onclick={recheck}>
        {t('setup.recheck')}
      </Button>
      {#if fixable > 0}
        <Button variant="primary" disabled={setup.busy !== null} onclick={() => void setup.fixAll()}>
          {t('setup.fix_all', { n: fixable })}
        </Button>
      {/if}
    </div>
  </div>

  {#snippet list(title: string, items: CheckRowModel[], from: number)}
    <section aria-label={title}>
      <h3>{title}</h3>
      <ul>
        {#each items as row, i (row.id)}
          <CheckRow
            {row}
            index={from + i}
            animate={motion.animate}
            result={setup.results[row.id]}
            busy={waits(row.action)}
            rootMissing={!root}
            onopen={(id) => void runtimes.openFolder(id)}
            oncopy={() => void copyRoot()}
            onaction={(action) => void act(row, action)}
          />
        {/each}
      </ul>
    </section>
  {/snippet}

  <div class="checks" role="group" aria-label={t('setup.checks.label')} aria-busy={setup.loading}>
    {#if groups.now.length > 0}
      {@render list(t('setup.group.now'), groups.now, 0)}
    {/if}
    {#each groups.fine as { topic, rows: items } (topic)}
      {@render list(t(TOPIC[topic]), items, groups.now.length)}
    {/each}
  </div>

  <div class="side">
    <ThisPc />
    <!-- Right under This PC: seen without scrolling. The help when something is wrong, else the import of saves. -->
    {#each trouble ? ['help', 'saves'] : ['saves', 'help'] as card (card)}
      {#if card === 'help'}<HelpCard />{:else}<SavesCard />{/if}
    {/each}
    <GameFilesCard />
    <!-- More below: the column's last 20 px fade while it can still scroll down. A layer over the cards, not a mask on
         the column: a mask there turns off the cards' backdrop blur. -->
    <div class="more" aria-hidden="true"></div>
  </div>
</div>

<style>
  .setup {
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
  .sum.ok {
    color: var(--ok);
    font-weight: var(--fw-bold);
  }
  .sum b {
    font-weight: var(--fw-bold);
    color: var(--warn);
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .checks {
    position: absolute;
    left: var(--page-margin);
    right: calc(var(--page-margin) + var(--side-w) + var(--page-gap));
    top: var(--page-content-top);
    bottom: var(--page-content-bottom);
    display: flex;
    flex-direction: column;
    gap: var(--side-gap);
    overflow: auto;
    scrollbar-gutter: stable;
  }
  /* A card each, as high as what it says: a short list leaves no empty panel. */
  .checks section {
    flex: none;
    padding: 12px 0 4px;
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
    list-style: none;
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
  /*
   * The scroll hint: it sits over the column's last 20 px (sticky, taking no room) while more is below, and fades out
   * over the last 20 px of scrolling. The scroll drives it, not a clock: nothing runs while the column stands still,
   * and a column that does not scroll has none (its scroll timeline is inactive, so the opacity stays 0).
   */
  .more {
    position: sticky;
    bottom: 0;
    height: var(--side-fade-h);
    margin-top: calc(-1 * (var(--side-fade-h) + var(--side-gap)));
    pointer-events: none;
    background: var(--side-fade);
    opacity: 0;
    animation: side-more linear both;
    animation-timeline: scroll(nearest block);
    animation-range: calc(100% - var(--side-fade-h)) 100%;
  }
  @keyframes side-more {
    from {
      opacity: 1;
    }
    to {
      opacity: 0;
    }
  }
  .checks::-webkit-scrollbar,
  .side::-webkit-scrollbar {
    width: 8px;
  }
  .checks::-webkit-scrollbar-thumb,
  .side::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
</style>
