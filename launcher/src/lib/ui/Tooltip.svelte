<script lang="ts">
  import type { Snippet } from 'svelte'

  let { text, children }: { text: string; children: Snippet } = $props()

  const uid = $props.id()
  const tipId = `${uid}-tip`

  let wrap: HTMLSpanElement | undefined = $state()
  let hovered = $state(false)
  let focused = $state(false)
  // Escape hides the tip until the pointer or the focus leaves and comes back (it must stay dismissable).
  let dismissed = $state(false)

  const shown = $derived((hovered || focused) && !dismissed)

  // The wrapped control is described by the tip: the first element of the content gets aria-describedby. The content
  // may swap that element later (an {#if} around the control): a child list observer moves the description along.
  $effect(() => {
    const element = wrap
    if (!element) return
    let described: Element | null = null
    const sync = (): void => {
      const target = element.firstElementChild
      if (target === described) return
      if (described) described.removeAttribute('aria-describedby')
      described = null
      if (target && !target.hasAttribute('aria-describedby')) {
        target.setAttribute('aria-describedby', tipId)
        described = target
      }
    }
    sync()
    const observer = new MutationObserver(sync)
    observer.observe(element, { childList: true })
    return () => {
      observer.disconnect()
      described?.removeAttribute('aria-describedby')
    }
  })

  function onkeydown(event: KeyboardEvent): void {
    // Escape that a control inside already used (an open list) is not the tip's to take; when the tip takes it, the key
    // is marked as used (not stopped): a drawer around the tip then stays open, and other listeners still see it.
    if (shown && event.key === 'Escape' && !event.defaultPrevented) {
      dismissed = true
      event.preventDefault()
    }
  }
</script>

<!-- The wrapper only listens; the wrapped control is what the keyboard reaches. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<span
  class="tip"
  bind:this={wrap}
  data-open={shown ? '' : undefined}
  onpointerenter={() => (hovered = true)}
  onpointerleave={() => {
    hovered = false
    dismissed = false
  }}
  onfocusin={() => (focused = true)}
  onfocusout={() => {
    focused = false
    dismissed = false
  }}
  {onkeydown}
>
  {@render children()}
  <span class="bubble" role="tooltip" id={tipId}>{text}</span>
</span>

<style>
  .tip {
    position: relative;
    display: inline-flex;
  }
  .bubble {
    position: absolute;
    z-index: 40;
    left: 50%;
    bottom: calc(100% + 8px);
    translate: -50% 0;
    padding: 6px 10px;
    border-radius: var(--r-button);
    background: var(--surface-menu);
    box-shadow: var(--shadow-tooltip);
    color: var(--fg);
    font-size: var(--fs-hint);
    font-weight: var(--fw-semi);
    white-space: nowrap;
    pointer-events: none;
    opacity: 0;
    visibility: hidden;
    transform: translateY(2px);
    transition:
      opacity var(--dur-menu-fade) ease,
      transform var(--dur-menu-move) var(--ease-out),
      visibility 0s linear var(--dur-menu-fade);
  }
  .tip[data-open] .bubble {
    opacity: 1;
    visibility: visible;
    transform: none;
    transition:
      opacity var(--dur-menu-fade) ease,
      transform var(--dur-menu-move) var(--ease-out),
      visibility 0s;
  }
</style>
