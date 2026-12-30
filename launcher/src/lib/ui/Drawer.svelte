<script lang="ts">
  import type { Snippet } from 'svelte'
  import { t } from '../i18n/index.svelte'

  let { open, title, onclose, children }: { open: boolean; title: string; onclose: () => void; children: Snippet } =
    $props()

  const uid = $props.id()
  const titleId = `${uid}-title`

  let panel: HTMLElement | undefined = $state()
  let body: HTMLElement | undefined = $state()
  let opener: HTMLElement | null = null
  let wasOpen = false

  const FOCUSABLE = 'a[href], button, input, select, textarea, [tabindex]'

  /** In the tab order: not disabled, not tabindex -1 (a Segmented's other radios), not hidden, not inert, not drawn off. */
  function tabbable(el: HTMLElement): boolean {
    if (el.hasAttribute('disabled') || el.getAttribute('tabindex') === '-1') return false
    if (el instanceof HTMLInputElement && el.type === 'hidden') return false
    // `hidden`, `inert` or `display: none` on the control or a box above it, up to the panel (the open drawer itself is
    // shown, so nothing beyond it is read), or `visibility` hidden on the control itself (it is inherited): no focus there.
    for (let node: HTMLElement | null = el; node; node = node.parentElement) {
      if (node.hasAttribute('hidden') || node.hasAttribute('inert')) return false
      if (getComputedStyle(node).display === 'none') return false
      if (node === panel) break
    }
    const visibility = getComputedStyle(el).visibility
    return visibility !== 'hidden' && visibility !== 'collapse'
  }

  // Opening takes the focus into the drawer; closing gives it back to what had it (the control that opened it). The body
  // takes it, at its top: Page Down and the arrows then scroll it while no control in it has the focus.
  // `preventScroll`: the drawer waits off to the right of the frame. The frame clips with `overflow: clip`, which no
  // focus() can scroll, but a browser without `clip` falls back to `overflow: hidden`, which a focus() can scroll: the
  // whole interface would jump left by the drawer's width, and stay there once it closed.
  $effect(() => {
    if (open && !wasOpen) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null
      if (body) body.scrollTop = 0
      body?.focus({ preventScroll: true })
    } else if (!open && wasOpen) {
      if (opener?.isConnected) opener.focus({ preventScroll: true })
      opener = null
    }
    wasOpen = open
  })

  /** Room left between a control brought into view and the body's edge: its focus ring. */
  const RING = 8

  /**
   * Focuses a control the Tab wrap goes to and brings it into view in the body alone: `focus()` without `preventScroll`
   * and `scrollIntoView()` scroll the frame around the drawer as well. The rects are in the window's pixels, the body
   * scrolls by its own, which the frame's zoom sets apart.
   */
  function goTo(control: HTMLElement): void {
    control.focus({ preventScroll: true })
    if (!body?.contains(control)) return
    const box = body.getBoundingClientRect()
    const at = control.getBoundingClientRect()
    const zoom = box.height / body.offsetHeight || 1
    if (at.top < box.top) body.scrollTop -= (box.top - at.top) / zoom + RING
    else if (at.bottom > box.bottom) body.scrollTop += (at.bottom - box.bottom) / zoom + RING
  }

  function onwindowkeydown(event: KeyboardEvent): void {
    // Escape that a control inside (a select's list, a key capture) already used does not close the drawer as well.
    if (open && event.key === 'Escape' && !event.defaultPrevented) {
      event.preventDefault()
      onclose()
    }
  }

  function onpanelkeydown(event: KeyboardEvent): void {
    if (event.key !== 'Tab' || !panel) return
    const items = [...panel.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(tabbable)
    const first = items[0]
    const last = items[items.length - 1]
    if (!first || !last) return
    const here = document.activeElement
    // A control the Tab order skips (tabindex -1: a Segmented's radio that was clicked) can hold the focus: from beyond
    // the last (or before the first) tabbable control the browser's own Tab would leave the drawer.
    const outside = here instanceof Node && !items.includes(here as HTMLElement)
    const afterLast = outside && !!(last.compareDocumentPosition(here) & Node.DOCUMENT_POSITION_FOLLOWING)
    const beforeFirst = outside && !!(first.compareDocumentPosition(here) & Node.DOCUMENT_POSITION_PRECEDING)
    if (event.shiftKey && (here === first || here === panel || beforeFirst)) {
      event.preventDefault()
      goTo(last)
    } else if (!event.shiftKey && (here === last || afterLast)) {
      event.preventDefault()
      goTo(first)
    }
  }
</script>

<svelte:window onkeydown={onwindowkeydown} />

<!-- The veil is a pointer shortcut for the close button and Escape, so it has no key handler of its own. -->
<div class="veil" class:on={open} aria-hidden="true" onclick={onclose}></div>
<div
  class="drawer"
  class:open
  role="dialog"
  aria-modal="true"
  aria-labelledby={titleId}
  aria-hidden={!open}
  inert={!open}
  tabindex="-1"
  bind:this={panel}
  onkeydown={onpanelkeydown}
>
  <button type="button" class="close" aria-label={t('ui.drawer.close')} onclick={onclose}>
    <svg viewBox="0 0 14 14" aria-hidden="true"><path d="M1 1l12 12M13 1L1 13" /></svg>
  </button>
  <h3 id={titleId}>{title}</h3>
  <div class="body" tabindex="-1" bind:this={body}>
    {@render children()}
  </div>
</div>

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 7;
    background: var(--surface-veil);
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--dur-veil) ease;
  }
  .veil.on {
    opacity: 1;
    pointer-events: auto;
  }
  .drawer {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    width: var(--drawer-w);
    z-index: 8;
    display: flex;
    flex-direction: column;
    padding: var(--drawer-top) 0 0;
    background: var(--surface-drawer);
    box-shadow: var(--shadow-drawer);
    transform: translateX(105%);
    visibility: hidden;
    outline: none;
    transition:
      transform var(--dur-drawer) var(--ease-out),
      visibility 0s linear var(--dur-drawer);
  }
  .drawer.open {
    transform: none;
    visibility: visible;
    transition:
      transform var(--dur-drawer) var(--ease-out),
      visibility 0s;
  }
  h3 {
    font-weight: var(--fw-bold);
    font-stretch: var(--stretch-mid);
    font-size: var(--fs-drawer-title);
    letter-spacing: var(--tracking-drawer-title);
    margin-bottom: 4px;
    padding: 0 var(--drawer-pad);
  }
  /* The frame clips what is taller than the window: the content scrolls here, under the title and the close button. The
     room at the right and at the foot is inside, so that the scroll bar (8px, base.css) stands at the drawer's edge. */
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 0 calc(var(--drawer-pad) - 8px) var(--drawer-pad) var(--drawer-pad);
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-gutter: stable;
    outline: none;
  }
  .body > :global(*) {
    flex: none;
  }
  .close {
    position: absolute;
    top: 18px;
    right: 18px;
    width: 34px;
    height: 34px;
    display: grid;
    place-items: center;
    opacity: 0.7;
  }
  .close:hover {
    opacity: 1;
  }
  .close svg {
    width: 14px;
    height: 14px;
    stroke: currentColor;
    stroke-width: 1.5;
    fill: none;
  }
</style>
