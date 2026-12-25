<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import Button from './Button.svelte'

  let {
    tone,
    title,
    body,
    actions = [],
    ondismiss,
  }: {
    tone: 'info' | 'warn' | 'error'
    title: string
    body?: string
    actions?: { label: string; onclick: () => void }[]
    ondismiss?: () => void
  } = $props()
</script>

<!-- An error interrupts the reader (alert); information and warnings wait for their turn (status). -->
<div class="notice {tone}" role={tone === 'error' ? 'alert' : 'status'}>
  <span class="ic" aria-hidden="true">{tone === 'info' ? 'i' : '!'}</span>
  <div class="txt">
    <b>{title}</b>
    {#if body}<p>{body}</p>{/if}
  </div>
  {#if ondismiss}
    <button type="button" class="x" aria-label={t('ui.notice.dismiss')} onclick={ondismiss}>
      <svg viewBox="0 0 11 11" aria-hidden="true"><path d="M1 1l9 9M10 1l-9 9" /></svg>
    </button>
  {/if}
  {#if actions.length > 0}
    <div class="acts">
      <!-- Keyed by position: two actions may share a label (a block keyed by label throws on duplicates). -->
      {#each actions as action, i (i)}
        <Button variant="ghost" small onclick={action.onclick}>{action.label}</Button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .notice {
    display: grid;
    grid-template-columns: 28px 1fr auto;
    gap: 4px 12px;
    align-items: start;
    padding: 14px 14px 14px 16px;
    border-radius: var(--r-notice);
    background: var(--surface-notice);
    backdrop-filter: var(--blur-panel);
  }
  .error {
    box-shadow: var(--shadow-notice-error);
  }
  .warn {
    box-shadow: var(--shadow-notice-warn);
  }
  .info {
    box-shadow: var(--shadow-notice-info);
  }
  .ic {
    width: 24px;
    height: 24px;
    border-radius: var(--r-round);
    display: grid;
    place-items: center;
    font-weight: var(--fw-heavy);
    font-size: 13px;
    margin-top: 1px;
  }
  .error .ic {
    background: var(--notice-icon-bg);
    color: var(--bad);
  }
  .warn .ic {
    background: var(--notice-icon-bg-warn);
    color: var(--warn);
  }
  .info .ic {
    background: var(--notice-icon-bg-info);
    color: var(--info);
  }
  /* An address or a path in an error has no space to break at. */
  .txt {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  b {
    display: block;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  /* On a row of their own, up to the edge under the cross: three of them fit. */
  .acts {
    grid-column: 2 / -1;
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 6px;
  }
  .x {
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    opacity: 0.6;
    border-radius: var(--r-control);
  }
  .x:hover {
    opacity: 1;
    background: var(--ui-hover);
  }
  .x svg {
    width: 11px;
    height: 11px;
    stroke: currentColor;
    stroke-width: 1.6;
    fill: none;
  }
</style>
