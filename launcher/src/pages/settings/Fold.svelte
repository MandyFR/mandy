<script lang="ts">
  import type { Snippet } from 'svelte'

  let {
    title,
    subtitle,
    open = $bindable(false),
    animate = false,
    children,
  }: { title: string; subtitle: string; open?: boolean; animate?: boolean; children: Snippet } = $props()

  const uid = $props.id()
  const bodyId = `${uid}-body`
</script>

<!-- A closed fold does not render its rows at all: nothing in it can take the focus or answer a search of the page. -->
<div class="fold" class:open>
  <button type="button" aria-expanded={open} aria-controls={open ? bodyId : undefined} onclick={() => (open = !open)}>
    <span class="t">
      <b>{title}</b>
      <span>{subtitle}</span>
    </span>
    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" /></svg>
  </button>
  {#if open}
    <div class="body" class:animate id={bodyId}>
      {@render children()}
    </div>
  {/if}
</div>

<style>
  .fold {
    margin-top: 18px;
    border-radius: var(--r-fold);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  button {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 16px;
    text-align: left;
  }
  .t b {
    display: block;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .t span {
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  svg {
    width: 12px;
    height: 12px;
    stroke: currentColor;
    stroke-width: 1.6;
    fill: none;
    transition: transform var(--dur-fold-chevron) var(--ease-out);
  }
  .open svg {
    transform: rotate(180deg);
  }
  .body {
    padding: 0 16px 10px;
  }
  .body.animate {
    animation: fold-in var(--dur-fold-rows) var(--ease-out) backwards;
  }
  @keyframes fold-in {
    from {
      opacity: 0;
      transform: translateY(-6px);
    }
  }
  /* Motion off (the game runs) and reduced motion: the chevron jumps and the rows appear at once. */
  :global(:root[data-motion='off']) svg {
    transition: none;
  }
  :global(:root[data-motion='off']) .body.animate {
    animation: none;
  }
  @media (prefers-reduced-motion: reduce) {
    svg {
      transition: none;
    }
    .body.animate {
      animation: none;
    }
  }
</style>
