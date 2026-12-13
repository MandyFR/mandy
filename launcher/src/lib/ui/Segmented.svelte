<script lang="ts" generics="T extends string">
  let {
    label,
    options,
    value,
    onchange,
  }: {
    label: string
    /** A `disabled` option is shown but not offered (Intel XeSS frame generation's 3× and up off Intel cards), its
     *  `title` saying why. */
    options: { value: T; label: string; disabled?: boolean; title?: string }[]
    value: T
    onchange: (value: T) => void
  } = $props()

  let radios: (HTMLButtonElement | undefined)[] = $state([])
  let group: HTMLDivElement | undefined = $state()
  let knob = $state({ x: 0, w: 0, placed: false })
  let animate = $state(false)

  const selected = $derived(options.findIndex((o) => o.value === value))
  // One radio is in the tab order: the selected one, else the first.
  const tabbable = $derived(selected >= 0 ? selected : 0)

  function place(): void {
    const el = radios[selected]
    knob = el ? { x: el.offsetLeft, w: el.offsetWidth, placed: true } : { x: 0, w: 0, placed: false }
  }

  // The knob follows the selected radio: after every DOM update that changes the value or the options.
  $effect(() => {
    void value
    void options
    place()
  })

  // Widths change with the font and the window zoom; the first placement must not slide in from the left.
  $effect(() => {
    if (!group) return
    const frame = requestAnimationFrame(() => (animate = true))
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(() => place()) : undefined
    observer?.observe(group)
    void document.fonts?.ready.then(place)
    return () => {
      cancelAnimationFrame(frame)
      observer?.disconnect()
    }
  })

  function move(to: number): void {
    const target = options[to]
    if (!target || target.disabled) return
    radios[to]?.focus()
    if (target.value !== value) onchange(target.value)
  }

  /** The next option that is offered from `from`, stepping by `step` (wrapping); `from` itself when none is. */
  function offered(from: number, step: 1 | -1): number {
    const count = options.length
    for (let i = 1; i <= count; i++) {
      const at = (((from + step * i) % count) + count) % count
      if (!options[at]?.disabled) return at
    }
    return from
  }

  function onkeydown(event: KeyboardEvent, index: number): void {
    const last = options.length - 1
    let to: number
    switch (event.key) {
      case 'ArrowRight':
      case 'ArrowDown':
        to = offered(index, 1)
        break
      case 'ArrowLeft':
      case 'ArrowUp':
        to = offered(index, -1)
        break
      case 'Home':
        to = offered(last, 1)
        break
      case 'End':
        to = offered(0, -1)
        break
      default:
        return
    }
    event.preventDefault()
    move(to)
  }
</script>

<div class="opts" role="radiogroup" aria-label={label} bind:this={group}>
  {#if knob.placed}
    <span class="k" class:animate aria-hidden="true" style:width="{knob.w}px" style:transform="translateX({knob.x}px)"
    ></span>
  {/if}
  {#each options as option, i (option.value)}
    <button
      type="button"
      role="radio"
      class="opt"
      class:on={i === selected}
      aria-checked={i === selected}
      tabindex={i === tabbable ? 0 : -1}
      disabled={option.disabled}
      title={option.title}
      bind:this={radios[i]}
      onclick={() => move(i)}
      onkeydown={(event) => onkeydown(event, i)}
    >
      {option.label}
    </button>
  {/each}
</div>

<style>
  .opts {
    display: inline-flex;
    gap: 2px;
    position: relative;
    background: var(--ui-track);
    border-radius: var(--r-segmented);
    padding: 2px;
  }
  .opt {
    position: relative;
    z-index: 1;
    padding: 5px 11px;
    font-size: var(--fs-control);
    color: var(--mute);
    transition: color var(--dur-button) ease;
    white-space: nowrap;
  }
  .opt:hover {
    color: var(--fg);
  }
  .opt:disabled {
    opacity: var(--dim-opacity);
    cursor: not-allowed;
  }
  .opt:disabled:hover {
    color: var(--mute);
  }
  .opt.on {
    color: var(--ink);
    font-weight: var(--fw-bold);
  }
  .k {
    position: absolute;
    top: 2px;
    bottom: 2px;
    left: 0;
    border-radius: var(--r-knob);
    background: var(--cream);
  }
  .k.animate {
    transition:
      transform var(--dur-segmented) var(--ease-out),
      width var(--dur-segmented) var(--ease-out);
  }
</style>
