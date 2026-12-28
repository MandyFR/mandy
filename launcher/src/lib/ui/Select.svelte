<script lang="ts" generics="T extends string">
  import { untrack } from 'svelte'
  import { placeMenu, type Anchor, type MenuPlace } from './menuPlace'

  interface Option {
    value: T
    label: string
    /** The heading it stands under; options of one heading follow each other. */
    group?: string
    /** A word at its right end ("Recommended"). */
    note?: string
  }

  let {
    label,
    options,
    value,
    onchange,
  }: { label: string; options: Option[]; value: T; onchange: (value: T) => void } = $props()

  const uid = $props.id()
  const listId = `${uid}-list`
  const optionId = (i: number): string => `${uid}-opt-${i}`
  const headingId = (group: string): string => `${uid}-group-${options.findIndex((o) => o.group === group)}`
  const optionHeading = (i: number): string => headingId(options[i]?.group ?? '')
  /** The heading over option `i`, when it is the first under it. */
  const headingOver = (i: number): string | undefined =>
    options[i]?.group !== options[i - 1]?.group ? options[i]?.group : undefined

  let root: HTMLDivElement | undefined = $state()
  let list: HTMLUListElement | undefined = $state()
  let open = $state(false)
  let active = $state(0)
  /** Where the list goes, in the CSS pixels of the button (the frame may be zoomed): from the button's rect. */
  let place = $state<MenuPlace>({ above: false, left: 0, top: 0, bottom: 0, minWidth: 0, maxWidth: 0, maxHeight: 260 })
  /** The button's rect and the frame's zoom when the list opened: the list is placed again once it is measured. */
  let anchor: { rect: Anchor; zoom: number } | null = null

  const current = $derived(options.find((o) => o.value === value))

  function placeAt(menuWidth: number): void {
    if (!anchor) return
    place = placeMenu(anchor.rect, { width: window.innerWidth, height: window.innerHeight }, anchor.zoom, menuWidth)
  }

  function show(): void {
    active = Math.max(
      0,
      options.findIndex((o) => o.value === value),
    )
    if (root) {
      const rect = root.getBoundingClientRect()
      // A zoomed frame: the rect is in window pixels, the list's offsets are in the button's own pixels.
      const zoom = root.offsetWidth > 0 && rect.width > 0 ? rect.width / root.offsetWidth : 1
      anchor = { rect: { left: rect.left, top: rect.top, bottom: rect.bottom, width: rect.width }, zoom }
      placeAt(0)
    }
    open = true
  }

  function close(): void {
    open = false
  }

  function pick(index: number): void {
    const option = options[index]
    close()
    if (option && option.value !== value) onchange(option.value)
  }

  function onkeydown(event: KeyboardEvent): void {
    const last = options.length - 1
    if (!open) {
      if (['Enter', ' ', 'ArrowDown', 'ArrowUp'].includes(event.key)) {
        event.preventDefault()
        show()
      }
      return
    }
    switch (event.key) {
      case 'ArrowDown':
        active = Math.min(last, active + 1)
        break
      case 'ArrowUp':
        active = Math.max(0, active - 1)
        break
      case 'Home':
        active = 0
        break
      case 'End':
        active = last
        break
      case 'Enter':
      case ' ':
        pick(active)
        break
      case 'Escape':
        close()
        break
      case 'Tab':
        close()
        return
      default:
        return
    }
    // The list took the key: nothing behind it (a drawer, the page) may act on it as well.
    event.preventDefault()
  }

  // A space that was taken on keydown must not click on keyup (Firefox does).
  function onkeyup(event: KeyboardEvent): void {
    if (event.key === ' ') event.preventDefault()
  }

  function onclick(): void {
    // No `detail` check: the keys that act on keydown prevent their own click, so a click with detail 0 is an
    // assistive technology's invoke (Narrator, UI Automation), which has no keydown to wait for.
    if (open) close()
    else show()
  }

  function onwindowpointerdown(event: PointerEvent): void {
    if (open && root && event.target instanceof Node && !root.contains(event.target)) close()
  }

  // The list is in the top layer, so it no longer moves with the button: it closes when the page moves under it.
  function onwindowscroll(event: Event): void {
    if (!open || !root) return
    const target = event.target
    if (
      target instanceof Node &&
      target !== list &&
      !list?.contains(target) &&
      (target === document || target.contains(root))
    )
      close()
  }

  // Top layer: a popover is not clipped by the scrolling panels around the button. (No Popover API: it is a plain list.)
  $effect(() => {
    const element = list
    if (!element) return
    // Without the API the attribute would only hide the list (a browser too old for it, jsdom): it is a plain list then.
    if (typeof element.showPopover === 'function') element.showPopover()
    else element.removeAttribute('popover')
    return () => {
      try {
        element.hidePopover?.()
      } catch {
        // Already gone with its parent.
      }
    }
  })

  // Its width is only known once it is drawn: place it again, so that it stays inside the window on the right. The layout
  // width (`offsetWidth`, in the frame's pixels, so times the zoom for window pixels): the rect of a list that is still
  // scaling in (menu-in starts at .98) is smaller than the list will be.
  $effect(() => {
    const element = list
    if (!element) return
    untrack(() => placeAt(element.offsetWidth * (anchor?.zoom ?? 1)))
  })
</script>

<svelte:window onpointerdown={onwindowpointerdown} onresize={close} onscrollcapture={onwindowscroll} />

<div class="select" bind:this={root}>
  <button
    type="button"
    class="sel"
    role="combobox"
    aria-label={label}
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls={open ? listId : undefined}
    aria-activedescendant={open ? optionId(active) : undefined}
    {onclick}
    {onkeydown}
    {onkeyup}
    onblur={close}
  >
    <span>{current?.label ?? ''}</span>
    <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1 3l4 4 4-4" /></svg>
  </button>
  {#if open}
    <!-- The list keeps the focus on the button (aria-activedescendant); a press on it must not blur the button. -->
    <ul
      id={listId}
      class="menu"
      class:above={place.above}
      popover="manual"
      bind:this={list}
      role="listbox"
      aria-label={label}
      style:left="{place.left}px"
      style:top={place.above ? undefined : `${place.top}px`}
      style:bottom={place.above ? `${place.bottom}px` : undefined}
      style:min-width="{place.minWidth}px"
      style:max-width="{place.maxWidth}px"
      style:max-height="{place.maxHeight}px"
      onmousedown={(event) => event.preventDefault()}
    >
      {#each options as option, i (option.value)}
        <!-- (A heading is no option: each says its own when it is read out.) -->
        {#if headingOver(i)}<li id={optionHeading(i)} class="group" role="presentation" aria-hidden="true">
            {option.group}
          </li>{/if}
        <!-- The keyboard acts on the combobox (aria-activedescendant); the options only take the pointer. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          id={optionId(i)}
          role="option"
          aria-selected={option.value === value}
          aria-describedby={option.group ? headingId(option.group) : undefined}
          class:on={option.value === value}
          class:active={i === active}
          onpointermove={() => (active = i)}
          onclick={() => pick(i)}
        >
          <span>{option.label}</span>
          {#if option.note}<span class="note">{option.note}</span>{/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .select {
    position: relative;
    display: inline-block;
  }
  .sel {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-width: var(--select-min-w);
    height: var(--select-h);
    padding: 0 10px 0 12px;
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    transition: background-color 150ms ease;
  }
  .sel:hover {
    background: var(--ui-field-hover);
  }
  .sel svg {
    width: 10px;
    height: 10px;
    stroke: currentColor;
    stroke-width: 1.6;
    fill: none;
    opacity: 0.7;
  }
  /* A popover: the browser puts it in the top layer; its own box rules (centred, bordered) are reset here. */
  .menu {
    position: fixed;
    inset: auto;
    box-sizing: border-box;
    width: max-content;
    height: auto;
    overflow: auto;
    margin: 0;
    padding: 4px;
    border: 0;
    color: inherit;
    list-style: none;
    border-radius: var(--r-menu);
    background: var(--surface-menu);
    box-shadow: var(--shadow-menu);
    transform-origin: 50% 0;
    animation: menu-in var(--dur-menu-move) var(--ease-out);
  }
  .menu.above {
    transform-origin: 50% 100%;
  }
  .menu li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 7px 10px;
    border-radius: var(--r-menu-item);
    font-size: var(--fs-control);
    color: var(--mute);
    cursor: pointer;
    white-space: nowrap;
  }
  .menu li.group {
    padding: 8px 10px 4px;
    font-size: var(--fs-small);
    font-weight: var(--fw-semi);
    color: var(--sub);
    cursor: default;
  }
  .menu li.group:not(:first-child) {
    margin-top: 4px;
    border-top: 1px solid var(--line);
    border-radius: 0;
  }
  .menu .note {
    margin-left: auto;
    padding: 0 7px;
    border-radius: var(--r-pill);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-badge);
    font-weight: var(--fw-semi);
    line-height: 16px;
    color: var(--ok);
  }
  .menu li.active {
    background: var(--ui-hover);
    color: var(--fg);
  }
  .menu li.on {
    color: var(--fg);
    font-weight: var(--fw-label);
  }
  .menu li.on::after {
    content: '✓';
    font-size: var(--fs-section);
  }
  .menu::-webkit-scrollbar {
    width: 6px;
  }
  .menu::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-knob);
  }
  @keyframes menu-in {
    from {
      opacity: 0;
      transform: translateY(-4px) scale(0.98);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .menu {
      animation: none;
    }
  }
</style>
