<script lang="ts">
  import type { Snippet } from 'svelte'

  let { title, children }: { title: string; children: Snippet } = $props()
</script>

<!-- A card of the side column, with its title. -->
<section class="panel">
  <h3>{title}</h3>
  {@render children()}
</section>

<style>
  .panel {
    padding: var(--card-pad);
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  h3 {
    margin-bottom: 8px;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
</style>
