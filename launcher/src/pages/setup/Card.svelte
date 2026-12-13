<script lang="ts">
  import type { Snippet } from 'svelte'

  let { title, children }: { title: string; children: Snippet } = $props()
</script>

<!-- The mockup's `.side .panel`: a glass card with a small uppercase title. -->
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
    margin-bottom: 10px;
    font-size: var(--fs-section);
    font-weight: var(--fw-label);
    font-stretch: var(--stretch-mid);
    letter-spacing: var(--tracking-section);
    text-transform: uppercase;
    color: var(--sub);
  }
</style>
