<script lang="ts">
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import type { CheckRowModel } from '../../lib/state/setupView'
  import Button from '../../lib/ui/Button.svelte'

  type Action = NonNullable<CheckRowModel['action']>

  let {
    row,
    index,
    animate,
    result,
    busy,
    rootMissing = false,
    onaction,
    onopen = () => {},
    oncopy = () => {},
  }: {
    row: CheckRowModel
    /** The row's place in the list: the entrance of row i starts 300 + 35 i ms after the page opens. */
    index: number
    /** The motion budget: the entrance only plays when it is on. */
    animate: boolean
    /** What this row's last fix answered (the backend's text, or its refusal). */
    result?: { text: string; failed: boolean }
    /** A fix, an install or a check is running: the buttons wait. */
    busy: boolean
    /** There is no leonida.exe path, so no runtime folder to open or copy. */
    rootMissing?: boolean
    onaction: (action: Action) => void
    /** Open the folder of a runtime package. */
    onopen?: (id: string) => void
    /** Copy the runtime root folder's path. */
    oncopy?: () => void
  } = $props()

  const ICONS: Record<CheckRowModel['tone'], string> = { ok: '✓', warn: '!', bad: '!', rec: 'i', busy: '↻' }

  // Written out in full so that `pnpm i18n` sees every id. An ok row says "OK" (or "Done") at its right already.
  const STATUS: Record<Exclude<CheckRowModel['tone'], 'ok'>, MessageId> = {
    warn: 'setup.status.warn',
    bad: 'setup.status.bad',
    rec: 'setup.status.rec',
    busy: 'setup.status.busy',
  }

  const label = (action: Action): string => {
    switch (action.kind) {
      case 'fix':
        return action.label
      case 'stop-fix':
        return t('setup.stop')
      case 'compile':
        return t('setup.shaders.compile')
      case 'install-runtimes':
      case 'reinstall-runtimes':
        return t('setup.runtimes.install')
      case 'import-runtime':
        return t('setup.runtimes.choose')
    }
  }

  const done = $derived(row.tone === 'ok' && result !== undefined && !result.failed)

  /** A row with nothing to do nor to read twice: one line, the fact at its end. */
  const fine = $derived(row.tone === 'ok' && !row.action && !result)

  /** The folders of the runtime packages are for the few who look for a file: behind a button. */
  let foldersOpen = $state(false)
  const foldersId = $props.id()
</script>

<li
  class="chk {row.tone}"
  class:in={animate}
  class:fine
  title={row.note}
  style={animate ? `animation-delay: ${300 + index * 35}ms` : undefined}
  data-check={row.id}
>
  <span class="ic" aria-hidden="true">{ICONS[row.tone]}</span>
  <div class="txt">
    <div class="tt">
      {row.title}{#if row.tone !== 'ok'}<span class="sr">, {t(STATUS[row.tone])}</span>{/if}{#if row.note}<span
          class="sr"
        >
          . {row.note}
        </span>{/if}
    </div>
    <div class="dd">
      {row.detail}{#if row.expected}<em>{` · ${row.expected}`}</em>{/if}
    </div>
    {#if row.folders && row.folders.length > 0 && foldersOpen}
      <div class="folders" id={foldersId}>
        {#each row.folders as folder (folder.id)}
          <Button variant="ghost" small disabled={rootMissing} onclick={() => onopen(folder.id)}>
            {t('setup.runtimes.open_folder', { folder: folder.name })}
          </Button>
        {/each}
        <button
          type="button"
          class="copy"
          disabled={rootMissing}
          aria-label={t('setup.runtimes.copy_path')}
          title={t('setup.runtimes.copy_path')}
          onclick={oncopy}
        >
          <span aria-hidden="true">⧉</span>
        </button>
      </div>
    {/if}
    {#if result}
      <div class="res" class:failed={result.failed}>{result.text}</div>
    {/if}
  </div>
  <span class="rt">
    {#if row.progress !== null}
      <span
        class="pbar"
        role="progressbar"
        aria-label={row.title}
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={Math.round(row.progress * 100)}
      >
        <i style="transform: scaleX({row.progress.toFixed(3)})"></i>
      </span>
    {/if}
    {#if row.action}
      {@const action = row.action}
      {#if row.flags.length > 0}
        <span class="flags">
          {#each row.flags as flag (flag)}
            <span>{flag === 'admin' ? t('setup.flag.admin') : t('setup.flag.restart')}</span>
          {/each}
        </span>
      {/if}
      <Button
        variant={action.kind === 'compile' || action.kind === 'import-runtime' || action.kind === 'stop-fix'
          ? 'ghost'
          : 'primary'}
        small
        disabled={busy}
        onclick={() => onaction(action)}
      >
        {label(action)}
      </Button>
    {:else if done}
      {t('setup.status.done')}
    {:else if row.tone === 'ok'}
      <span class="sr">{t('setup.status.ok')}</span>
    {/if}
    {#if row.folders && row.folders.length > 0}
      <button
        type="button"
        class="more"
        aria-expanded={foldersOpen}
        aria-controls={foldersOpen ? foldersId : undefined}
        onclick={() => (foldersOpen = !foldersOpen)}
      >
        {t('setup.runtimes.folders')}
      </button>
    {/if}
  </span>
</li>

<style>
  .chk {
    display: grid;
    grid-template-columns: 30px 1fr auto;
    align-items: center;
    gap: 2px 12px;
    padding: 6px 16px 6px 14px;
    border-top: 1px solid var(--line);
    list-style: none;
  }
  .chk.fine {
    min-height: 38px;
    border-top-color: var(--row-line);
  }
  .fine .txt {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0 18px;
  }
  .fine .folders {
    flex: 1 0 100%;
    margin-bottom: 3px;
  }
  .more {
    font-size: var(--fs-hint);
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .more:hover {
    color: var(--fg);
  }
  /* The entrance: the delay is set per row (inline) so the rows come one after the other. */
  .in {
    animation: chk-in 420ms var(--ease-out) backwards;
  }
  @keyframes chk-in {
    from {
      opacity: 0;
      transform: translateX(-8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
  .ic {
    width: 22px;
    height: 22px;
    border-radius: var(--r-round);
    display: grid;
    place-items: center;
    font-size: 12px;
    font-weight: var(--fw-heavy);
  }
  .ok .ic {
    background: rgba(159, 224, 181, 0.16);
    color: var(--ok);
  }
  .warn .ic {
    background: var(--notice-icon-bg-warn);
    color: var(--warn);
  }
  .bad .ic {
    background: var(--notice-icon-bg);
    color: var(--bad);
  }
  .rec .ic {
    background: var(--notice-icon-bg-info);
    color: var(--info);
  }
  .busy .ic {
    background: var(--notice-icon-bg-info);
    color: var(--accent);
  }
  /* Read by screen readers only. */
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .tt {
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
    line-height: 1.3;
  }
  .dd {
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
    font-variant-numeric: tabular-nums;
  }
  .dd em {
    font-style: normal;
    color: var(--sub);
  }
  .folders {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-top: 5px;
  }
  .copy {
    width: var(--button-h-small);
    height: var(--button-h-small);
    display: grid;
    place-items: center;
    border-radius: var(--r-button);
    box-shadow: inset 0 0 0 1px var(--ui-ghost-line);
    font-size: var(--fs-button-small);
  }
  .copy:hover:not(:disabled) {
    background: var(--ui-hover);
  }
  .copy:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .res {
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--ok);
  }
  .res.failed {
    color: var(--bad);
  }
  .rt {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .flags {
    display: inline-flex;
    gap: 4px;
  }
  .flags span {
    font-size: var(--fs-tiny);
    padding: 2px 6px;
    border-radius: var(--r-knob);
    color: var(--sub);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .pbar {
    width: 110px;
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
