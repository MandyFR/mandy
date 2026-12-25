<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { REST_MS, useHelp, type Help } from './help.svelte'

  /**
   * One line of SETTINGS: a name, what must be known without asking (`note`), and a control. What the setting does is in
   * the help card at the right while the row is the topic, and always there for a screen reader (the row's description).
   */
  let {
    id,
    label,
    help,
    note = '',
    changed = false,
    dimmed = false,
    wide = false,
    children,
    foot,
  }: {
    id: string
    label: string
    /** Read when the row is the topic, so it follows the setting. */
    help: () => Help
    /** Shown on the row itself: why it cannot be used, a conflict. */
    note?: string
    changed?: boolean
    dimmed?: boolean
    /** The control under the name, over the whole width. */
    wide?: boolean
    children: Snippet
    foot?: Snippet
  } = $props()

  const topic = useHelp()
  const chosen = $derived(topic.id === id)
  const about = $derived(help())

  // The first row of a page is its topic until another is.
  $effect(() => {
    if (topic.id === null) select()
  })

  function select(): void {
    topic.select(id, () => help())
  }

  let rest: ReturnType<typeof setTimeout> | undefined
  onDestroy(() => clearTimeout(rest))
</script>

<!-- The row only listens; its control is what is pressed. -->
<div
  class="row"
  class:chosen
  class:mod={changed}
  class:dim={dimmed}
  class:wide
  role="group"
  aria-labelledby="name-{id}"
  aria-describedby={[note && `note-${id}`, about.text && `hint-${id}`].filter(Boolean).join(' ') || undefined}
  data-row={id}
  data-changed={changed ? 'true' : undefined}
  data-dimmed={dimmed ? 'true' : undefined}
  onpointerenter={() => (rest = setTimeout(select, REST_MS))}
  onpointerleave={() => clearTimeout(rest)}
  onpointerdown={select}
  onfocusin={select}
>
  <div class="l">
    <b id="name-{id}" title={changed ? t('settings.changed') : undefined}>{label}</b>
    {#if about.text}<span class="sr" id="hint-{id}">{about.text}</span>{/if}
  </div>
  <div class="ctl" inert={dimmed}>
    {@render children()}
  </div>
  {#if note}<span class="note" id="note-{id}">{note}</span>{/if}
  {#if changed && about.reset}
    <!-- For the keyboard: the help card's button is not next in the order of Tab, and the topic moves on the way. -->
    <button type="button" class="back" aria-label="{t('settings.help.reset')} {label}" onclick={() => about.reset?.()}>
      {t('settings.help.reset')}
    </button>
  {/if}
  {@render foot?.()}
</div>

<style>
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    align-content: center;
    column-gap: 14px;
    min-height: var(--row-min-h);
    padding: 6px 14px;
    border-radius: var(--r-pills);
  }
  .row.wide {
    grid-template-columns: 1fr;
    row-gap: 6px;
    padding-bottom: 10px;
  }
  /* A line between two rows, not beside the chosen one. */
  :global(.row) + .row::before {
    content: '';
    position: absolute;
    left: 14px;
    right: 14px;
    top: 0;
    height: 1px;
    background: var(--row-line);
  }
  .row.chosen::before,
  :global(.row.chosen) + .row::before {
    display: none;
  }
  .row.chosen {
    background: var(--ui-field);
  }
  .row.chosen::after {
    content: '';
    position: absolute;
    left: 0;
    top: 13px;
    bottom: 13px;
    width: 2px;
    border-radius: 2px;
    background: var(--cream);
  }
  .l {
    min-width: 0;
  }
  b {
    display: block;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
    line-height: 1.3;
  }
  .row.mod b::after {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-left: 8px;
    vertical-align: 2px;
    border-radius: var(--r-round);
    background: var(--accent);
  }
  /* Under the name and the control: beside a wide one there is no room for a sentence. */
  .note {
    grid-column: 1 / -1;
    margin-top: 2px;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
  .row.dim b,
  .row.dim .ctl {
    opacity: var(--dim-opacity);
  }
  .row.dim .ctl {
    pointer-events: none;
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
  /* Out of sight until Tab reaches it. */
  .back {
    position: absolute;
    right: 14px;
    bottom: -9px;
    z-index: 2;
    padding: 2px 8px;
    border-radius: var(--r-button);
    background: var(--cream);
    color: var(--ink);
    font-size: var(--fs-small);
    font-weight: var(--fw-bold);
  }
  .back:not(:focus-visible) {
    width: 1px;
    height: 1px;
    padding: 0;
    overflow: hidden;
    clip-path: inset(50%);
  }
</style>
