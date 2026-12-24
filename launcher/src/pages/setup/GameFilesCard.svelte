<script lang="ts">
  import type { GameFileProblem } from '../../lib/backend/types'
  import { formatCount } from '../../lib/i18n/format'
  import { t, tBackend, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { formatGb } from '../../lib/state/setupView'
  import Card from './Card.svelte'
  import { messageOf } from '../../lib/util'

  const { gamefiles, notices, run } = useStores()

  // Written out in full so that `pnpm i18n` sees every id.
  const PROBLEM: Record<GameFileProblem['kind'], MessageId> = {
    missing: 'setup.files.problem.missing',
    size: 'setup.files.problem.size',
    changed: 'setup.files.problem.changed',
    unreadable: 'setup.files.problem.unreadable',
  }

  const state = $derived(gamefiles.state)
  const checking = $derived(state.kind === 'checking')
  const runActive = $derived(run.state.kind !== 'ready' && run.state.kind !== 'failed')

  /** The share of bytes read, 0 to 1; a finished clean check is full. */
  const share = $derived.by(() => {
    if (state.kind === 'done' && state.result.state === 'ok') return 1
    if (state.kind !== 'checking' || !state.progress || state.progress.totalBytes <= 0) return 0
    return Math.min(1, state.progress.doneBytes / state.progress.totalBytes)
  })

  /** The bar knows its value: a check that has not read anything yet has none. */
  const measured = $derived(state.kind !== 'checking' || share > 0)

  const text = $derived.by(() => {
    switch (state.kind) {
      case 'idle':
        return t('setup.files.idle')
      case 'checking':
        return state.progress
          ? t('setup.files.progress', {
              done: formatCount(state.progress.doneFiles),
              total: formatCount(state.progress.totalFiles),
              gb: formatGb(state.progress.doneBytes),
              totalGb: formatGb(state.progress.totalBytes),
            })
          : t('setup.files.starting')
      case 'failed':
        // The backend's own sentence: translated when the window's language has it.
        return tBackend(state.message)
      case 'done':
        switch (state.result.state) {
          case 'ok':
            return t('setup.files.ok_now', { n: formatCount(state.result.total) })
          case 'bad':
            return t('setup.files.bad', {
              n: formatCount(state.result.problems.length),
              total: formatCount(state.result.total),
            })
          case 'cancelled':
            return t('setup.files.cancelled')
          case 'noFolder':
            return t('setup.files.no_folder')
        }
    }
    return ''
  })

  /** What a screen reader hears: the progress counts change every few hundred ms and stay out of it. */
  const announced = $derived(checking ? t('setup.files.starting') : text)

  const problems = $derived(state.kind === 'done' && state.result.state === 'bad' ? state.result.problems : [])

  async function cancel(): Promise<void> {
    try {
      await gamefiles.cancel()
    } catch (error) {
      notices.push({ tone: 'error', title: t('setup.files.cancel_failed'), body: messageOf(error) })
    }
  }
</script>

<Card title={t('setup.files.title')}>
  <div class="gf" class:busy={checking}>
    {#if checking || share > 0}
      <div
        class="bar2"
        role="progressbar"
        aria-label={t('setup.files.title')}
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={measured ? Math.round(share * 100) : undefined}
      >
        <i style="transform: scaleX({share.toFixed(3)})"></i>
      </div>
    {/if}
    <!-- The status below says the same thing unless a check is counting: then the counts are only here. -->
    <p class="txt" class:failed={state.kind === 'failed'} aria-hidden={announced === text ? 'true' : undefined}>
      {text}
    </p>
    <p class="sr" role="status">{announced}</p>
    {#if problems.length > 0}
      <p class="txt">{t('setup.files.bad_hint')}</p>
      <ul class="problems">
        {#each problems as problem (problem.name)}
          <li>
            <span class="name">{problem.name}</span>
            <span>{t(PROBLEM[problem.kind], { found: problem.found ?? 0, expected: problem.expected })}</span>
          </li>
        {/each}
      </ul>
    {/if}
    <p class="go">
      {#if checking}
        <button type="button" class="lnk" onclick={() => void cancel()}>{t('setup.files.cancel')}</button>
      {:else}
        <button type="button" class="lnk" disabled={runActive} onclick={() => void gamefiles.start()}>
          {t('setup.files.check')}
        </button>
      {/if}
    </p>
  </div>
</Card>

<style>
  .txt {
    font-size: var(--fs-control);
    color: var(--mute);
    margin-top: 8px;
    font-variant-numeric: tabular-nums;
  }
  /* Read by screen readers only (the live region of the card). */
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .txt.failed {
    color: var(--bad);
  }
  .bar2 {
    height: 4px;
    border-radius: var(--r-bar);
    background: var(--update-track);
    overflow: hidden;
    margin-top: 10px;
  }
  .bar2 i {
    display: block;
    height: 100%;
    background: var(--ok);
    transform-origin: 0 50%;
  }
  .busy .bar2 i {
    background: var(--accent);
  }
  .problems {
    list-style: none;
    padding: 0;
    margin: 8px 0 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    max-height: 96px;
    overflow: auto;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .problems li {
    display: flex;
    justify-content: space-between;
    gap: 10px;
  }
  .name {
    font-family: var(--font-mono);
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .go {
    margin-top: 6px;
  }
  .lnk {
    padding: 0;
    color: var(--fg);
    border-bottom: 1px solid var(--lnk-line);
    white-space: nowrap;
    font-size: var(--fs-control);
  }
  .lnk:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
