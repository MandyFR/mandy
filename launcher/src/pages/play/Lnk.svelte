<script lang="ts">
  import type { Snippet } from 'svelte'

  let { onclick, disabled = false, children }: { onclick: () => void; disabled?: boolean; children: Snippet } = $props()
</script>

<!-- The mockup's `.lnk`: an underlined text action inside a line of text. -->
<button type="button" class="lnk" {disabled} {onclick}>{@render children()}</button>

<style>
  /* A button where the mockup has an <a>: no padding, so the underline is as wide as the words. */
  .lnk {
    padding: 0;
    color: var(--fg);
    border-bottom: 1px solid var(--lnk-line);
    white-space: nowrap;
    font-size: inherit;
    line-height: inherit;
  }
  .lnk:hover:not(:disabled) {
    border-color: var(--fg);
  }
  .lnk:disabled {
    color: var(--mute);
    cursor: default;
  }
</style>
