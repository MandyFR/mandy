<script lang="ts">
  import { formatBytes } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'

  /** What is about to happen to the files of the mods folder, each kind under its own title. */
  interface Shown {
    to: string
    size?: number
  }
  let { added, replaced, kept, removed }: { added: Shown[]; replaced: Shown[]; kept: Shown[]; removed: Shown[] } =
    $props()

  const groups = $derived(
    [
      { title: t('mods.changes.added'), files: added },
      { title: t('mods.changes.replaced'), files: replaced },
      { title: t('mods.changes.removed'), files: removed },
      { title: t('mods.changes.kept'), files: kept },
    ].filter((group) => group.files.length > 0),
  )
</script>

<!-- A long list scrolls: the keyboard has to reach it for that. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="files" role="group" tabindex="0" aria-label={t('mods.changes.title')}>
  {#each groups as group (group.title)}
    <h4>{group.title}</h4>
    <ul aria-label={group.title}>
      {#each group.files as file (file.to)}
        <li>
          <span class="to">{file.to}</span>
          {#if file.size !== undefined}<span class="size">{formatBytes(file.size)}</span>{/if}
        </li>
      {/each}
    </ul>
  {/each}
</div>

<style>
  .files {
    max-height: 190px;
    margin-top: 12px;
    padding: 2px 10px 6px;
    overflow-y: auto;
    border-radius: var(--r-callout);
    background: var(--ui-field);
  }
  h4 {
    margin: 8px 0 2px;
    font-size: var(--fs-hint);
    font-weight: var(--fw-semi);
    color: var(--mute);
  }
  ul {
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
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
</style>
