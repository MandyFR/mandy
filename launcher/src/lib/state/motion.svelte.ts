// The motion budget: whether anything may animate right now. No polling: input events only store a time, and one
// timeout per rule (idle, blur) wakes the check once the limit can have passed, re-arming for what is left.
// It also keeps the window's own state (shown, minimised, focused): `seen` says whether anyone can see the window change,
// which the session clock follows too.

import { untrack } from 'svelte'
import type { Unlisten } from '../backend/events'
import type { WindowControls } from '../backend/window'
import { BLUR_LIMIT_MS, IDLE_LIMIT_MS, motionAllowed } from './motionRules'

export interface MotionEnv {
  now(): number
  /** Runs `fn` once after `ms`; the returned function cancels it. */
  setTimer(fn: () => void, ms: number): () => void
  listen(target: 'document' | 'window', type: string, h: () => void): () => void
  visible(): boolean
  /** Whether the window has the focus at start: asked once, after `onFocusChanged` is in place. */
  focused(): Promise<boolean>
  /** The Tauri window's focus changes: in the exe the page's `hasFocus()` stays true behind another app. */
  onFocusChanged(h: (focused: boolean) => void): Promise<Unlisten>
  reducedMotion(): { matches: boolean; onChange(h: () => void): () => void }
  minimized(): Promise<boolean>
  onResized(h: () => void): Promise<Unlisten>
}

/** What counts as the user touching the launcher. */
const INPUT_EVENTS = ['pointermove', 'pointerdown', 'keydown', 'wheel', 'touchstart'] as const
/** The inputs that reach the page only once its window is in front (a pointer move or a wheel reaches it behind too). */
const FRONT_INPUTS: ReadonlySet<string> = new Set(['pointerdown', 'keydown'])

/**
 * The page, the media query and the Tauri window behind a `MotionEnv`. `isForeground` asks Windows whether the
 * launcher's window (or a window it owns) is the foreground window: the starting focus. When it fails, Tauri's
 * `isFocused()` answers instead.
 */
export function createMotionEnv(win: WindowControls, isForeground: () => Promise<boolean>): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer(fn, ms) {
      const id = setTimeout(fn, ms)
      return () => clearTimeout(id)
    },
    listen(target, type, h) {
      const node: EventTarget = target === 'document' ? document : window
      node.addEventListener(type, h, { passive: true })
      return () => node.removeEventListener(type, h)
    },
    visible: () => document.visibilityState === 'visible',
    focused: () => isForeground().catch(() => win.isFocused()),
    onFocusChanged: (h) => win.onFocusChanged(h),
    reducedMotion() {
      const query = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null
      return {
        get matches() {
          return query?.matches ?? false
        },
        onChange(h) {
          query?.addEventListener('change', h)
          return () => query?.removeEventListener('change', h)
        },
      }
    },
    minimized: () => win.isMinimized(),
    onResized: (h) => win.onResized(h),
  }
}

export class Motion {
  #animate = $state(true)
  #intro = $state(true)

  readonly #env: MotionEnv
  readonly #playing: () => boolean
  readonly #reduced: { matches: boolean; onChange(h: () => void): () => void }
  readonly #unlisten: Array<() => void> = []
  readonly #stopEffects: () => void

  // The window's state, reactive: `seen` is read by the session clock's readers.
  #visible = $state(true)
  /** Focused until the starting answer or a focus event says otherwise (see the constructor). */
  #focused = $state(true)
  #minimized = $state(false)
  #lastInput: number
  #blurAt: number
  #idleTimer: (() => void) | null = null
  #blurTimer: (() => void) | null = null
  #minimizedCall = 0
  /** Counts the focus events: an answer (at start, or after a press) asked before the last one is stale. */
  #focusEvents = 0
  #destroyed = false

  /** Whether continuous animations may run. */
  get animate(): boolean {
    return this.#animate
  }

  /** Whether the intro reveal plays: it is skipped under reduced motion. */
  get intro(): boolean {
    return this.#intro
  }

  /**
   * Whether someone can see the window change: shown, not minimised and focused. No grace after a blur, unlike motion:
   * with the game in front the launcher is not looked at.
   */
  get seen(): boolean {
    return this.#visible && !this.#minimized && this.#focused
  }

  constructor(env: MotionEnv, playing: () => boolean) {
    this.#env = env
    this.#playing = playing
    this.#reduced = env.reducedMotion()
    this.#visible = env.visible()
    this.#lastInput = this.#blurAt = env.now()

    for (const type of INPUT_EVENTS) this.#unlisten.push(env.listen('document', type, () => this.#onInput(type)))
    this.#unlisten.push(
      env.listen('document', 'visibilitychange', () => {
        this.#visible = env.visible()
        this.#update()
      }),
      this.#reduced.onChange(() => this.#update()),
    )

    // The focus changes come from the Tauri window's focus events (on Windows: WebView2's own focus), not from the
    // page: WebView2 says `hasFocus()` true while another app is in front. The starting focus is asked once the
    // listener is in place (`env.focused`: whether the window is the foreground one), so no change is missed; an event
    // that comes while the answer is on its way wins. The exe started from a background process gets no focus event
    // while it stays behind, so without that answer it would count as focused. Until the answer, and if it cannot be
    // had, the window counts as focused. Brought to the front later it may still get no focus event (Tauri sends one
    // only when its own state was not focused already), so a press or a key in the page asks again (`#onInput`).
    env
      .onFocusChanged((focused) => {
        this.#focusEvents++
        this.#setFocused(focused)
      })
      .then(
        (off) => {
          if (this.#destroyed) off()
          else this.#unlisten.push(off)
        },
        () => {},
      )
      .then(() => {
        if (!this.#destroyed) this.#readFocused()
      })

    this.#readMinimized()
    env
      .onResized(() => this.#readMinimized())
      .then(
        (off) => {
          if (this.#destroyed) off()
          else this.#unlisten.push(off)
        },
        () => {},
      )

    // `playing` is the app's own state: when it changes the rules are checked again.
    this.#stopEffects = $effect.root(() => {
      $effect(() => {
        this.#playing()
        untrack(() => this.#update())
      })
    })
    this.#update()
  }

  destroy(): void {
    if (this.#destroyed) return
    this.#destroyed = true
    this.#stopEffects()
    this.#idleTimer?.()
    this.#blurTimer?.()
    this.#idleTimer = this.#blurTimer = null
    for (const off of this.#unlisten.splice(0)) off()
  }

  #onInput(type: string): void {
    // Not focused, yet pressed: the window is likely in front again without a focus event. Ask, no timer.
    if (!this.#focused && FRONT_INPUTS.has(type)) this.#readFocused()
    const now = this.#env.now()
    const wasIdle = now - this.#lastInput > IDLE_LIMIT_MS
    this.#lastInput = now
    if (wasIdle) this.#update()
  }

  #readFocused(): void {
    const events = this.#focusEvents
    this.#env.focused().then(
      (value) => {
        if (events === this.#focusEvents) this.#setFocused(value)
      },
      () => {},
    )
  }

  #setFocused(focused: boolean): void {
    if (this.#destroyed || focused === this.#focused) return
    this.#focused = focused
    if (!focused) this.#blurAt = this.#env.now()
    this.#update()
  }

  #readMinimized(): void {
    const call = ++this.#minimizedCall
    const apply = (value: boolean): void => {
      if (this.#destroyed || call !== this.#minimizedCall) return
      this.#minimized = value
      this.#update()
    }
    // A window that cannot answer (no Tauri) is not minimised.
    this.#env.minimized().then(apply, () => apply(false))
  }

  #update(): void {
    if (this.#destroyed) return
    const now = this.#env.now()
    const reducedMotion = this.#reduced.matches
    const playing = this.#playing()
    const msSinceInput = now - this.#lastInput
    const msSinceBlur = this.#focused ? 0 : now - this.#blurAt
    this.#animate = motionAllowed({
      reducedMotion,
      visible: this.#visible,
      minimized: this.#minimized,
      focused: this.#focused,
      playing,
      msSinceInput,
      msSinceBlur,
    })
    this.#intro = !reducedMotion

    // No timer while the reason to stop is not about time: nothing to wake up for.
    const stopped = reducedMotion || playing || !this.#visible || this.#minimized
    if (stopped || msSinceInput > IDLE_LIMIT_MS) {
      this.#idleTimer?.()
      this.#idleTimer = null
    } else if (!this.#idleTimer) {
      this.#idleTimer = this.#env.setTimer(() => this.#wake('idle'), IDLE_LIMIT_MS - msSinceInput + 1)
    }
    if (stopped || this.#focused || msSinceBlur > BLUR_LIMIT_MS) {
      this.#blurTimer?.()
      this.#blurTimer = null
    } else if (!this.#blurTimer) {
      this.#blurTimer = this.#env.setTimer(() => this.#wake('blur'), BLUR_LIMIT_MS - msSinceBlur + 1)
    }
  }

  /** A timeout ran: look at the clock again, which re-arms the rule if input or focus moved its limit. */
  #wake(rule: 'idle' | 'blur'): void {
    if (rule === 'idle') this.#idleTimer = null
    else this.#blurTimer = null
    this.#update()
  }
}
