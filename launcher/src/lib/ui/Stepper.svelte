<script lang="ts" generics="T extends string">
  import { fit } from './fit'

  /**
   * A value among ordered choices, from the least to the most: one press on an arrow goes a step, the small bars say how
   * far along it is and take a press each. For the keyboard and a screen reader it is one slider: Left / Down and
   * Right / Up go a step, Home and End to the ends, and the choice's own words are read.
   */
  let {
    label,
    options,
    value,
    fromAuto,
    onchange,
  }: {
    label: string
    options: { value: T; label: string }[]
    value: T
    /** With an "Auto" first (`default`), where the first step from it lands. */
    fromAuto?: T
    onchange: (value: T) => void
  } = $props()

  let root: HTMLDivElement | undefined = $state()

  const at = $derived(options.findIndex((o) => o.value === value))
  const shown = $derived(options[at]?.label ?? value)
  const auto = $derived(options[0]?.value === 'default')
  /** "Auto" and "Off" come before the scale: they have no bar, and light none. */
  const before = $derived(options.findIndex((o) => o.value !== 'default' && o.value !== 'off'))
  const scale = $derived(options.slice(before))
  const last = $derived(options.length - 1)

  function go(to: number): void {
    const target = options[Math.min(last, Math.max(0, to))]
    if (target && target.value !== value) onchange(target.value)
  }

  function step(by: 1 | -1): void {
    // From "Auto" upwards: to what the game does by itself, not to the bottom of the scale.
    const landing = auto && at === 0 && by === 1 ? options.findIndex((o) => o.value === fromAuto) : -1
    go(landing > 0 ? landing : at + by)
  }

  /** A press anywhere in it gives the slider the focus, not the arrow or the bar under the pointer. */
  function onmousedown(event: MouseEvent): void {
    event.preventDefault()
    root?.focus({ preventScroll: true })
  }

  function onkeydown(event: KeyboardEvent): void {
    switch (event.key) {
      case 'ArrowRight':
      case 'ArrowUp':
        step(1)
        break
      case 'ArrowLeft':
      case 'ArrowDown':
        step(-1)
        break
      case 'Home':
        go(0)
        break
      case 'End':
        go(last)
        break
      default:
        return
    }
    event.preventDefault()
  }
</script>

<div
  class="stepper"
  role="slider"
  tabindex="0"
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={last}
  aria-valuenow={Math.max(0, at)}
  aria-valuetext={shown}
  bind:this={root}
  {onkeydown}
  {onmousedown}
>
  <!-- The arrows and the bars are the pointer's way in; the keyboard and a screen reader have the slider. -->
  <button type="button" class="go" tabindex="-1" aria-hidden="true" disabled={at <= 0} onclick={() => step(-1)}>
    <svg viewBox="0 0 8 12"><path d="M6 1.5L1.5 6 6 10.5" /></svg>
  </button>
  <span class="mid" aria-hidden="true">
    <span class="v" use:fit={shown}>{shown}</span>
    <span class="bars">
      {#each scale as option, i (option.value)}
        <button
          type="button"
          tabindex="-1"
          class:on={i <= at - before}
          title={option.label}
          onclick={() => go(i + before)}
        >
          <i></i>
        </button>
      {/each}
    </span>
  </span>
  <button type="button" class="go" tabindex="-1" aria-hidden="true" disabled={at >= last} onclick={() => step(1)}>
    <svg viewBox="0 0 8 12"><path d="M2 1.5L6.5 6 2 10.5" /></svg>
  </button>
</div>

<style>
  .stepper {
    display: flex;
    align-items: stretch;
    width: var(--stepper-w);
    height: var(--stepper-h);
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background-color var(--dur-button) ease;
  }
  .stepper:hover {
    background: var(--ui-field-hover);
  }
  .stepper:focus {
    outline: none;
  }
  .stepper:focus-visible {
    outline: var(--focus-ring);
    outline-offset: var(--focus-offset);
  }
  .go {
    flex: none;
    width: 28px;
    display: grid;
    place-items: center;
    color: var(--mute);
    transition: color var(--dur-button) ease;
  }
  .go:hover:not(:disabled) {
    color: var(--fg);
  }
  .go:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .go svg {
    width: 7px;
    height: 11px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
  }
  .mid {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 1px;
  }
  .v {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: center;
    font-size: calc(var(--fs-control) * var(--fit, 1));
    font-weight: var(--fw-bold);
    line-height: 16px;
    font-variant-numeric: tabular-nums;
  }
  .bars {
    display: flex;
    gap: 4px;
  }
  /* Taller than it looks, to be pressed. */
  .bars button {
    flex: 1;
    min-width: 0;
    padding: 3px 0 4px;
  }
  .bars i {
    display: block;
    height: 3px;
    border-radius: 2px;
    background: var(--stepper-bar);
    transition: background-color var(--dur-button) ease;
  }
  .bars button.on i {
    background: var(--accent);
  }
  .bars button:hover i {
    background: var(--fg);
  }
</style>
