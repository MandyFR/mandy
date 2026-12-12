<script lang="ts">
  import type { Snippet } from 'svelte'

  let {
    variant,
    disabled = false,
    small = false,
    onclick,
    describedby,
    children,
  }: {
    variant: 'primary' | 'ghost' | 'danger'
    disabled?: boolean
    /** The 28 px size of the mockup's `.btn.small`. */
    small?: boolean
    onclick: () => void
    /** The id of the element that says more about the button (why it is greyed, for one). */
    describedby?: string
    children: Snippet
  } = $props()
</script>

<button type="button" class="btn {variant}" class:small {disabled} {onclick} aria-describedby={describedby}>
  {@render children()}
</button>

<style>
  .btn {
    height: var(--button-h);
    padding: var(--button-pad);
    border-radius: var(--r-button);
    font-weight: var(--fw-bold);
    font-size: var(--fs-button);
    letter-spacing: var(--tracking-button);
    white-space: nowrap;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    transition:
      background-color var(--dur-button) ease,
      transform var(--dur-button-press) var(--ease-out),
      color var(--dur-button) ease,
      box-shadow var(--dur-button) ease;
  }
  .btn:active:not(:disabled) {
    transform: scale(0.97);
  }
  .small {
    height: var(--button-h-small);
    padding: var(--button-pad-small);
    font-size: var(--fs-button-small);
  }
  .primary {
    background: var(--cream);
    color: var(--ink);
  }
  .primary:hover:not(:disabled) {
    background: var(--white);
  }
  .ghost {
    box-shadow: inset 0 0 0 1px var(--ui-ghost-line);
  }
  .ghost:hover:not(:disabled) {
    background: var(--ui-hover);
  }
  .danger {
    box-shadow: inset 0 0 0 1px var(--bad);
    color: var(--bad);
  }
  .danger:hover:not(:disabled) {
    background: var(--ui-hover);
  }
  .btn:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
