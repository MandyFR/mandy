import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { Motion, createMotionEnv, type MotionEnv } from './motion.svelte'

interface FakeEnv extends MotionEnv {
  setTimerCalls: number
  cancelCalls: number
  active(): number
  fire(target: 'document' | 'window', type: string): void
  set(patch: { visible?: boolean; focused?: boolean; reduced?: boolean; minimized?: boolean }): void
  resize(): void
  unlistened: number
  /** How many Tauri focus listeners are in place. */
  focusListeners(): number
}

function fakeEnv(): FakeEnv {
  const state = { visible: true, focused: true, reduced: false, minimized: false }
  const handlers = new Map<string, Set<() => void>>()
  const reducedHandlers = new Set<() => void>()
  const resizeHandlers = new Set<() => void>()
  const focusHandlers = new Set<(focused: boolean) => void>()
  let active = 0
  const env: FakeEnv = {
    setTimerCalls: 0,
    cancelCalls: 0,
    unlistened: 0,
    active: () => active,
    now: () => Date.now(),
    setTimer(fn, ms) {
      env.setTimerCalls++
      active++
      let live = true
      const id = setTimeout(() => {
        if (!live) return
        live = false
        active--
        fn()
      }, ms)
      return () => {
        if (!live) return
        live = false
        active--
        env.cancelCalls++
        clearTimeout(id)
      }
    },
    listen(target, type, h) {
      const key = `${target}:${type}`
      const set = handlers.get(key) ?? new Set()
      set.add(h)
      handlers.set(key, set)
      return () => {
        set.delete(h)
        env.unlistened++
      }
    },
    visible: () => state.visible,
    focused: () => Promise.resolve(state.focused),
    onFocusChanged(h) {
      focusHandlers.add(h)
      return Promise.resolve(() => {
        focusHandlers.delete(h)
        env.unlistened++
      })
    },
    reducedMotion: () => ({
      get matches() {
        return state.reduced
      },
      onChange(h) {
        reducedHandlers.add(h)
        return () => reducedHandlers.delete(h)
      },
    }),
    minimized: () => Promise.resolve(state.minimized),
    onResized(h) {
      resizeHandlers.add(h)
      return Promise.resolve(() => resizeHandlers.delete(h))
    },
    fire(target, type) {
      handlers.get(`${target}:${type}`)?.forEach((h) => h())
    },
    set(patch) {
      if (patch.visible !== undefined) {
        state.visible = patch.visible
        env.fire('document', 'visibilitychange')
      }
      // The Tauri window's focus event, as `onFocusChanged` gives it.
      if (patch.focused !== undefined) {
        state.focused = patch.focused
        focusHandlers.forEach((h) => h(state.focused))
      }
      if (patch.reduced !== undefined) {
        state.reduced = patch.reduced
        reducedHandlers.forEach((h) => h())
      }
      if (patch.minimized !== undefined) state.minimized = patch.minimized
    },
    resize() {
      resizeHandlers.forEach((h) => h())
    },
    focusListeners: () => focusHandlers.size,
  }
  return env
}

let playing = $state(false)
let motion: Motion | null = null

const start = (env: MotionEnv) => (motion = new Motion(env, () => playing))
const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms)

beforeEach(() => {
  vi.useFakeTimers()
  playing = false
})
afterEach(() => {
  motion?.destroy()
  motion = null
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('Motion', () => {
  test('animates at start, with the intro', () => {
    const m = start(fakeEnv())
    expect(m.animate).toBe(true)
    expect(m.intro).toBe(true)
  })

  test('stops after 120 001 ms without input, and an input brings it back', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(120_000)
    expect(m.animate).toBe(true)
    await tick(1)
    expect(m.animate).toBe(false)
    env.fire('document', 'pointermove')
    expect(m.animate).toBe(true)
    await tick(119_000)
    expect(m.animate).toBe(true)
    await tick(2_000)
    expect(m.animate).toBe(false)
  })

  test('an input in the middle pushes the stop back: the timer re-arms for the remainder', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(100_000)
    env.fire('document', 'keydown')
    const calls = env.setTimerCalls
    await tick(20_001) // the first timeout fires at 120 001 and finds only 20 001 ms of idleness
    expect(m.animate).toBe(true)
    expect(env.setTimerCalls).toBe(calls + 1)
    await tick(100_000)
    expect(m.animate).toBe(false)
  })

  test('input events do not arm a timer by themselves', async () => {
    const env = fakeEnv()
    start(env)
    const calls = env.setTimerCalls
    for (let i = 0; i < 500; i++) env.fire('document', 'pointermove')
    expect(env.setTimerCalls).toBe(calls)
    expect(env.active()).toBeLessThanOrEqual(1)
  })

  test('blur: still true at 29 s, false at 31 s; focus brings it back', async () => {
    const env = fakeEnv()
    const m = start(env)
    env.set({ focused: false })
    await tick(29_000)
    expect(m.animate).toBe(true)
    await tick(2_000)
    expect(m.animate).toBe(false)
    env.set({ focused: true })
    expect(m.animate).toBe(true)
  })

  test('focus before the 30 s ends cancels the blur rule', async () => {
    const env = fakeEnv()
    const m = start(env)
    env.set({ focused: false })
    await tick(10_000)
    env.set({ focused: true })
    env.fire('document', 'pointermove')
    await tick(60_000)
    expect(m.animate).toBe(true)
  })

  test('the 30 s count from the blur itself, not from the start', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(100_000)
    env.fire('document', 'pointermove')
    env.set({ focused: false })
    await tick(29_000)
    expect(m.animate).toBe(true)
    await tick(2_000)
    expect(m.animate).toBe(false)
  })

  test('a blur right at the start gets its 30 s from then', async () => {
    const env = fakeEnv()
    const m = start(env)
    env.set({ focused: false })
    expect(m.animate).toBe(true)
    await tick(30_001)
    expect(m.animate).toBe(false)
  })

  test('hidden: false at once, no timer left; visible again: true again', async () => {
    const env = fakeEnv()
    const m = start(env)
    env.set({ visible: false })
    expect(m.animate).toBe(false)
    expect(env.active()).toBe(0)
    const calls = env.setTimerCalls
    await tick(100_000)
    expect(env.setTimerCalls).toBe(calls)
    env.set({ visible: true })
    expect(m.animate).toBe(true)
  })

  test('a window that starts hidden arms no timer', async () => {
    const env = fakeEnv()
    env.set({ visible: false })
    const m = start(env)
    expect(m.animate).toBe(false)
    expect(env.setTimerCalls).toBe(0)
    await tick(500_000)
    expect(env.setTimerCalls).toBe(0)
  })

  test('the game playing: false, and no timer is armed or kept', async () => {
    const env = fakeEnv()
    const m = start(env)
    playing = true
    flushSync()
    expect(m.animate).toBe(false)
    expect(env.active()).toBe(0)
    const calls = env.setTimerCalls
    await tick(100_000)
    expect(env.setTimerCalls).toBe(calls)
    playing = false
    flushSync()
    expect(m.animate).toBe(true)
    expect(env.active()).toBeGreaterThan(0)
  })

  test('a game already running at start: no timer', () => {
    playing = true
    const env = fakeEnv()
    const m = start(env)
    expect(m.animate).toBe(false)
    expect(env.setTimerCalls).toBe(0)
  })

  test('reduced motion: no animation and no intro, even with input; no timer', () => {
    const env = fakeEnv()
    env.set({ reduced: true })
    const m = start(env)
    expect(m.animate).toBe(false)
    expect(m.intro).toBe(false)
    env.fire('document', 'pointermove')
    expect(m.animate).toBe(false)
    expect(env.setTimerCalls).toBe(0)
  })

  test('reduced motion switched on and off while open', () => {
    const env = fakeEnv()
    const m = start(env)
    env.set({ reduced: true })
    expect(m.animate).toBe(false)
    expect(m.intro).toBe(false)
    env.set({ reduced: false })
    expect(m.animate).toBe(true)
  })

  test('minimised after a resize: false, no timer; restored: true', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    env.set({ minimized: true })
    env.resize()
    await tick(0)
    expect(m.animate).toBe(false)
    expect(env.active()).toBe(0)
    env.set({ minimized: false })
    env.resize()
    await tick(0)
    expect(m.animate).toBe(true)
  })

  test('a window that starts minimised stops once the first answer arrives', async () => {
    const env = fakeEnv()
    env.set({ minimized: true })
    const m = start(env)
    await tick(0)
    expect(m.animate).toBe(false)
    expect(env.active()).toBe(0)
  })

  test('a minimised() that fails counts as not minimised', async () => {
    const env = fakeEnv()
    env.minimized = () => Promise.reject(new Error('no window'))
    const m = start(env)
    await tick(0)
    expect(m.animate).toBe(true)
  })

  test('focus is the Tauri window’s: the page’s own blur and focus events change nothing', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    env.fire('window', 'blur')
    await tick(31_000)
    expect(m.animate).toBe(true)
    expect(m.seen).toBe(true)
  })

  test('a focus subscription that fails still asks the starting focus', async () => {
    const env = fakeEnv()
    env.set({ focused: false })
    env.onFocusChanged = () => Promise.reject(new Error('no window'))
    const m = start(env)
    await tick(0)
    expect(m.seen).toBe(false)
  })

  test('the starting focus is asked once the focus listener is in place, not before', async () => {
    const env = fakeEnv()
    let subscribed: (off: () => void) => void = () => {}
    env.onFocusChanged = () => new Promise((resolve) => (subscribed = resolve))
    const asked = vi.spyOn(env, 'focused')
    start(env)
    await tick(0)
    expect(asked).not.toHaveBeenCalled()
    subscribed(() => {})
    await tick(0)
    expect(asked).toHaveBeenCalledOnce()
  })

  test('a focus event that comes while the starting answer is on its way wins', async () => {
    const env = fakeEnv()
    let answer: (focused: boolean) => void = () => {}
    env.focused = () => new Promise((resolve) => (answer = resolve))
    const m = start(env)
    await tick(0)
    env.set({ focused: false })
    answer(true)
    await tick(0)
    expect(m.seen).toBe(false)
    await tick(31_000)
    expect(m.animate).toBe(false)
  })

  test('a focus event equal to the default that comes while a stale "not focused" is on its way wins too', async () => {
    const env = fakeEnv()
    let answer: (focused: boolean) => void = () => {}
    env.focused = () => new Promise((resolve) => (answer = resolve))
    const m = start(env)
    await tick(0)
    env.set({ focused: true })
    answer(false)
    await tick(0)
    expect(m.seen).toBe(true)
  })

  /** An env whose foreground answer the test sets without a focus event (Tauri may send none). */
  function foregroundEnv(foreground: boolean) {
    const env = fakeEnv()
    const state = { foreground }
    env.focused = () => Promise.resolve(state.foreground)
    const asked = vi.spyOn(env, 'focused')
    return { env, state, asked }
  }

  test('not focused at start, then a press in the page: the foreground is asked again and the window is seen', async () => {
    const { env, state, asked } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    expect(m.seen).toBe(false)
    state.foreground = true
    env.fire('document', 'pointerdown')
    await tick(0)
    expect(asked).toHaveBeenCalledTimes(2)
    expect(m.seen).toBe(true)
    await tick(31_000)
    expect(m.animate).toBe(true)
  })

  test('not focused, a key press asks again too', async () => {
    const { env, state } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    state.foreground = true
    env.fire('document', 'keydown')
    await tick(0)
    expect(m.seen).toBe(true)
  })

  test('not focused, a pointer move or a wheel asks nothing: they reach a window behind another app too', async () => {
    const { env, state, asked } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    state.foreground = true
    env.fire('document', 'pointermove')
    env.fire('document', 'wheel')
    await tick(0)
    expect(asked).toHaveBeenCalledOnce()
    expect(m.seen).toBe(false)
  })

  test('focused, a press asks nothing', async () => {
    const { env, asked } = foregroundEnv(true)
    start(env)
    await tick(0)
    env.fire('document', 'pointerdown')
    env.fire('document', 'keydown')
    await tick(0)
    expect(asked).toHaveBeenCalledOnce()
  })

  test('a press still behind (the answer says not in front) keeps the window not seen', async () => {
    const { env, asked } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    env.fire('document', 'pointerdown')
    await tick(0)
    expect(asked).toHaveBeenCalledTimes(2)
    expect(m.seen).toBe(false)
  })

  test('a focus event that comes while a press’s answer is on its way wins', async () => {
    const { env } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    let answer: (focused: boolean) => void = () => {}
    const ask = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)))
    env.focused = ask
    env.fire('document', 'pointerdown')
    expect(ask).toHaveBeenCalledOnce()
    env.set({ focused: true })
    env.set({ focused: false })
    answer(true)
    await tick(0)
    expect(m.seen).toBe(false)
  })

  test('a press’s answer that comes after destroy changes nothing', async () => {
    const { env } = foregroundEnv(false)
    const m = start(env)
    await tick(0)
    let answer: (focused: boolean) => void = () => {}
    const ask = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)))
    env.focused = ask
    env.fire('document', 'pointerdown')
    expect(ask).toHaveBeenCalledOnce()
    m.destroy()
    answer(true)
    await tick(0)
    expect(m.seen).toBe(false)
    motion = null
  })

  test('a starting focus that cannot be read leaves the window focused', async () => {
    const env = fakeEnv()
    env.focused = () => Promise.reject(new Error('no window'))
    const m = start(env)
    await tick(31_000)
    expect(m.seen).toBe(true)
    expect(m.animate).toBe(true)
  })

  test('destroy before the focus subscription resolves still releases it', async () => {
    const env = fakeEnv()
    let released = 0
    env.onFocusChanged = () => Promise.resolve(() => void released++)
    const m = start(env)
    m.destroy()
    await tick(0)
    expect(released).toBe(1)
    motion = null
  })

  test('destroy removes every listener and timer; a late onResized is released at once', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    m.destroy()
    expect(env.active()).toBe(0)
    expect(env.unlistened).toBeGreaterThan(0)
    expect(env.focusListeners()).toBe(0)
    const before = env.setTimerCalls
    env.fire('document', 'pointermove')
    env.fire('window', 'blur')
    await tick(200_000)
    expect(env.setTimerCalls).toBe(before)
    motion = null
  })

  test('destroy before the resize subscription resolves still releases it', async () => {
    const env = fakeEnv()
    let released = 0
    env.onResized = () => Promise.resolve(() => void released++)
    const m = start(env)
    m.destroy()
    await tick(0)
    expect(released).toBe(1)
    motion = null
  })
})

describe('Motion.seen: someone can see the window change', () => {
  test('true while visible, not minimised and focused', async () => {
    const m = start(fakeEnv())
    await tick(0)
    expect(m.seen).toBe(true)
  })

  test('unfocused: false at once (no 30 s grace, unlike motion), focused again: true', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    env.set({ focused: false })
    expect(m.seen).toBe(false)
    expect(m.animate).toBe(true)
    env.set({ focused: true })
    expect(m.seen).toBe(true)
  })

  test('a window not in front at start (and no focus event ever) is not seen once the answer comes', async () => {
    const env = fakeEnv()
    env.set({ focused: false })
    const m = start(env)
    await tick(0)
    expect(m.seen).toBe(false)
    await tick(30_001)
    expect(m.animate).toBe(false)
  })

  test('hidden: false; visible again: true', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    env.set({ visible: false })
    expect(m.seen).toBe(false)
    env.set({ visible: true })
    expect(m.seen).toBe(true)
  })

  test('minimised, though focused and visible: false; restored: true', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    env.set({ minimized: true })
    env.resize()
    await tick(0)
    expect(m.seen).toBe(false)
    env.set({ minimized: false })
    env.resize()
    await tick(0)
    expect(m.seen).toBe(true)
  })

  test('the game playing does not change it: the session clock must be seen while it plays', async () => {
    const m = start(fakeEnv())
    await tick(0)
    playing = true
    flushSync()
    expect(m.animate).toBe(false)
    expect(m.seen).toBe(true)
  })

  test('an effect that reads it runs again when it changes', async () => {
    const env = fakeEnv()
    const m = start(env)
    await tick(0)
    const runs: boolean[] = []
    const stop = $effect.root(() => {
      $effect(() => void runs.push(m.seen))
    })
    flushSync()
    env.set({ focused: false })
    flushSync()
    env.set({ focused: true })
    flushSync()
    stop()
    expect(runs).toEqual([true, false, true])
  })
})

describe('createMotionEnv', () => {
  test('reads the page and the window it is given', async () => {
    const win = {
      minimize: vi.fn(),
      restore: vi.fn(),
      toggleMaximize: vi.fn(),
      close: vi.fn(),
      startDragging: vi.fn(),
      isMaximized: vi.fn(),
      isMinimized: vi.fn().mockResolvedValue(true),
      onFiles: vi.fn(),
      onResized: vi.fn().mockResolvedValue(() => {}),
      isFocused: vi.fn().mockResolvedValue(false),
      onFocusChanged: vi.fn().mockResolvedValue(() => {}),
    }
    const env = createMotionEnv(win, () => Promise.resolve(true))
    expect(typeof env.now()).toBe('number')
    expect(env.visible()).toBe(true)
    expect(await env.focused()).toBe(true)
    expect(win.isFocused).not.toHaveBeenCalled()
    expect(await env.minimized()).toBe(true)
    await env.onResized(() => {})
    expect(win.onResized).toHaveBeenCalledOnce()
    const onFocus = vi.fn()
    await env.onFocusChanged(onFocus)
    expect(win.onFocusChanged).toHaveBeenCalledWith(onFocus)
    const fn = vi.fn()
    const cancel = env.setTimer(fn, 10)
    cancel()
    vi.advanceTimersByTime(20)
    expect(fn).not.toHaveBeenCalled()
    const off = env.listen('document', 'x-test', fn)
    document.dispatchEvent(new Event('x-test'))
    expect(fn).toHaveBeenCalledOnce()
    off()
    document.dispatchEvent(new Event('x-test'))
    expect(fn).toHaveBeenCalledOnce()
  })

  /** A Tauri window that answers `focused` and never sends a focus event. */
  const quietWindow = (focused: boolean) => ({
    minimize: vi.fn(),
    restore: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
    startDragging: vi.fn(),
    isMaximized: vi.fn(),
    isMinimized: vi.fn().mockResolvedValue(false),
    onFiles: vi.fn(),
    onResized: vi.fn().mockResolvedValue(() => {}),
    isFocused: vi.fn().mockResolvedValue(focused),
    onFocusChanged: vi.fn().mockResolvedValue(() => {}),
  })

  test('a launcher started behind another app is not seen: the foreground answer says so, though hasFocus() says true and no focus event comes', async () => {
    // The exe started from a background process: Windows never gave it the foreground, so no focus event ever comes.
    vi.spyOn(document, 'hasFocus').mockReturnValue(true)
    const win = quietWindow(true)
    const m = start(createMotionEnv(win, () => Promise.resolve(false)))
    await tick(0)
    expect(m.seen).toBe(false)
    await tick(30_001)
    expect(m.animate).toBe(false)
  })

  test('the launcher in front at start is seen: the foreground answer wins over isFocused()', async () => {
    // tao's own flag (isFocused) can say false while the focus sits in WebView2.
    const win = quietWindow(false)
    const m = start(createMotionEnv(win, () => Promise.resolve(true)))
    await tick(60_000)
    expect(m.seen).toBe(true)
    expect(win.isFocused).not.toHaveBeenCalled()
  })

  test('when the foreground question fails, the starting focus is Tauri’s isFocused()', async () => {
    const win = quietWindow(false)
    const m = start(createMotionEnv(win, () => Promise.reject(new Error('no command'))))
    await tick(0)
    expect(win.isFocused).toHaveBeenCalledOnce()
    expect(m.seen).toBe(false)
  })

  test('Motion follows the Tauri focus with the page’s hasFocus() stuck at true: blurred 31 s, no motion; focused, motion', async () => {
    // WebView2 in the real exe: document.hasFocus() true while another application is in front.
    vi.spyOn(document, 'hasFocus').mockReturnValue(true)
    const focusHandlers = new Set<(focused: boolean) => void>()
    const win = {
      minimize: vi.fn(),
      restore: vi.fn(),
      toggleMaximize: vi.fn(),
      close: vi.fn(),
      startDragging: vi.fn(),
      isMaximized: vi.fn(),
      isMinimized: vi.fn().mockResolvedValue(false),
      onFiles: vi.fn(),
      onResized: vi.fn().mockResolvedValue(() => {}),
      isFocused: vi.fn().mockResolvedValue(true),
      onFocusChanged: (h: (focused: boolean) => void) => {
        focusHandlers.add(h)
        return Promise.resolve(() => void focusHandlers.delete(h))
      },
    }
    const m = start(createMotionEnv(win, () => Promise.resolve(true)))
    await tick(0)
    expect(m.seen).toBe(true)
    focusHandlers.forEach((h) => h(false))
    // The page still says it has the focus, and tells so.
    window.dispatchEvent(new Event('focus'))
    expect(m.seen).toBe(false)
    await tick(29_000)
    expect(m.animate).toBe(true)
    await tick(2_000)
    expect(m.animate).toBe(false)
    focusHandlers.forEach((h) => h(true))
    expect(m.animate).toBe(true)
    expect(m.seen).toBe(true)
  })

  test('without matchMedia (jsdom) motion is not reduced', () => {
    const env = createMotionEnv({ isMinimized: vi.fn(), onResized: vi.fn() } as never, () => Promise.resolve(true))
    const mq = env.reducedMotion()
    expect(mq.matches).toBe(false)
    mq.onChange(() => {})()
  })
})
