import { tick } from 'svelte'

/**
 * Runs `update` (the state change that swaps the page) inside a View Transition when the webview has the API, else
 * straight away. The callback waits for Svelte's DOM update, so the browser takes its "new" snapshot after the swap.
 * The promise settles with the transition (a skipped transition counts as finished) and rejects if `update` throws; in
 * the fallback `update` runs before this function returns.
 *
 * While the animation runs the browser hit-tests none of the captured page, so a press and its click land on <html>. A
 * press ends the animation at once, and its click goes to the control under it in the final layout when that control is
 * what the player saw there (`mayReplay`).
 */
export function withViewTransition(update: () => void): Promise<void> {
  if (typeof document.startViewTransition !== 'function') {
    update()
    return Promise.resolve()
  }
  /** The boxes before and after the update of the parts marked `data-vt-moves` and of the controls inside them. */
  const boxes: Boxes = new Map()
  /** When the animation started (`performance.now()`); null before. */
  let started: number | null = null
  const transition = document.startViewTransition(async () => {
    // A part or control that unmounts here is not measured again: the one in its place has no boxes, so it counts as
    // moved (a detached element's box is empty anyway).
    const watched = [...document.querySelectorAll('[data-vt-moves]')].flatMap((mover) => [
      mover,
      ...mover.querySelectorAll(PRESSABLE),
    ])
    const before = watched.map((element) => element.getBoundingClientRect())
    update()
    await tick()
    watched.forEach((element, i) => {
      const was = before[i]
      if (was) boxes.set(element, [was, element.getBoundingClientRect()])
    })
  })
  // A skipped or failed transition rejects `ready`; `finished` carries the outcome.
  transition.ready.then(
    () => (started = performance.now()),
    () => {},
  )
  const onpress = (event: PointerEvent): void => {
    transition.skipTransition()
    replayClick(event.clientX, event.clientY, started === null ? 0 : performance.now() - started, boxes)
  }
  const stop = (): void => window.removeEventListener('pointerdown', onpress, { capture: true })
  window.addEventListener('pointerdown', onpress, { capture: true })
  transition.finished.then(stop, stop)
  return transition.finished
}

type Boxes = Map<Element, [before: DOMRect, after: DOMRect]>

/** More than 1 px apart on any side. */
function movedApart(a: DOMRect, b: DOMRect): boolean {
  return (
    Math.max(
      Math.abs(a.left - b.left),
      Math.abs(a.top - b.top),
      Math.abs(a.right - b.right),
      Math.abs(a.bottom - b.bottom),
    ) > 1
  )
}

const PRESSABLE =
  'button, [role="tab"], [role="button"], a[href], input, label, select, textarea, [role="switch"], [role="radio"], [role="checkbox"]'

const inside = (box: DOMRect, x: number, y: number): boolean =>
  x >= box.left && x <= box.right && y >= box.top && y <= box.bottom

/** A time token of the root's style in ms; null when it is missing or does not read. */
const token = (name: string): number | null =>
  durationMs(getComputedStyle(document.documentElement).getPropertyValue(name))

/** The control at a point of the window, if any. */
function pressableAt(x: number, y: number): HTMLElement | null {
  const control = document.elementFromPoint(x, y)?.closest(PRESSABLE)
  return control instanceof HTMLElement ? control : null
}

/**
 * Waits for the click of a press made at (x, y) during a page change. That click went to the common parent of the
 * press and the release (<html>, or another element that is no control); it goes to the control both are over instead,
 * when `mayReplay` agrees. The next press forgets it.
 */
function replayClick(x: number, y: number, elapsed: number, boxes: Boxes): void {
  const forget = (): void => {
    window.removeEventListener('click', onclick, { capture: true })
    window.removeEventListener('pointerdown', forget, { capture: true })
  }
  const onclick = (event: MouseEvent): void => {
    forget()
    // A click that reached its control needs nothing.
    if (event.target instanceof Element && event.target.closest(PRESSABLE)) return
    const control = pressableAt(x, y)
    if (!control || control !== pressableAt(event.clientX, event.clientY)) return
    const mover = control.closest('[data-vt-moves]')
    const moverBoxes = mover ? boxes.get(mover) : undefined
    const own = boxes.get(control)
    const delay = token('--dur-page-in-delay')
    const fadeIn = token('--dur-page-in')
    const replay = mayReplay({
      inMoved: mover !== null && (!moverBoxes || movedApart(...moverBoxes)),
      sameBox: own !== undefined && own.every((box) => inside(box, x, y)),
      inEntering: control.closest('[data-vt-enters]') !== null,
      elapsed,
      travel: token('--dur-morph'),
      // A third into its fade-in (ease-out) the page is mostly opaque and nearly in place.
      enterAt: delay === null || fadeIn === null ? null : delay + fadeIn / 3,
    })
    if (!replay) return
    // The control's own click stands for this one: nothing else hears the click on their common parent.
    event.stopImmediatePropagation()
    control.click()
    // A field takes the keys of a real click on it.
    if (control.matches('input, select, textarea')) control.focus()
  }
  window.addEventListener('click', onclick, { capture: true })
  window.addEventListener('pointerdown', forget, { capture: true })
}

/** Where a press made during a page change found its control in the final layout, and when it came. */
export interface LostPress {
  /** The control is inside a part marked `data-vt-moves` that moved in this page change. */
  inMoved: boolean
  /** The press was inside the control's own box both before and after the update. */
  sameBox: boolean
  /** The control is inside the incoming page (marked `data-vt-enters`). */
  inEntering: boolean
  /** Milliseconds from the start of the animation to the press. */
  elapsed: number
  /** Milliseconds the moving parts travel (`--dur-morph`); null when unknown. */
  travel: number | null
  /** Milliseconds from the start until the incoming page is fairly visible; null when unknown. */
  enterAt: number | null
}

/**
 * Whether the control under a press lost to a page change gets the click: only when it is what the player saw there.
 * An unknown time refuses.
 */
export function mayReplay(press: LostPress): boolean {
  // What moved was seen elsewhere while it travelled: the control now under the press may be its neighbour, unless the
  // press was on that same control before and after.
  const travelled = press.travel !== null && press.elapsed >= press.travel
  if (press.inMoved && !press.sameBox && !travelled) return false
  // The incoming page is invisible, then faint, for its first moments: what the player saw there was the old page.
  return !press.inEntering || (press.enterAt !== null && press.elapsed >= press.enterAt)
}

/** A CSS time ("240ms", "0.24s") in milliseconds; null when there is none or it does not read. */
export function durationMs(value: string): number | null {
  const match = /^(-?[\d.]+)(ms|s)$/.exec(value.trim())
  if (!match) return null
  const n = Number(match[1])
  if (!Number.isFinite(n)) return null
  return match[2] === 's' ? n * 1000 : n
}
