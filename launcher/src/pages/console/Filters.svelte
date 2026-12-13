<script lang="ts">
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import type { LogFilter } from '../../lib/state/logBuffer'

  let {
    filter,
    counts,
    onselect,
  }: { filter: LogFilter; counts: Record<LogFilter, number>; onselect: (filter: LogFilter) => void } = $props()

  const PILLS: { id: LogFilter; label: MessageId }[] = [
    { id: 'all', label: 'console.filter.all' },
    { id: 'game', label: 'console.filter.game' },
    { id: 'shaders', label: 'console.filter.shaders' },
    { id: 'errors', label: 'console.filter.errors' },
  ]
</script>

<div class="pills">
  {#each PILLS as pill (pill.id)}
    <button type="button" aria-pressed={filter === pill.id} onclick={() => onselect(pill.id)}>
      {t(pill.label)} <small>{counts[pill.id]}</small>
    </button>
  {/each}
</div>

<style>
  .pills {
    display: inline-flex;
    gap: 2px;
    background: var(--ui-track);
    border-radius: var(--r-pills);
    padding: 3px;
  }
  button {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 5px 11px;
    border-radius: var(--r-pill);
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    color: var(--mute);
    transition:
      background-color 150ms ease,
      color 150ms ease;
  }
  small {
    font-size: var(--fs-badge);
    color: var(--sub);
    font-variant-numeric: tabular-nums;
  }
  button[aria-pressed='true'] {
    background: var(--cream);
    color: var(--ink);
  }
  button[aria-pressed='true'] small {
    color: var(--ui-pill-count-on);
  }
</style>
