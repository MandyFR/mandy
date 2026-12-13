import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { durationMs, mayReplay, withViewTransition } from './viewTransition'

type Doc = { startViewTransition?: unknown }

afterEach(() => {
  delete (document as Doc).startViewTransition
})

test('without the API the update runs synchronously', async () => {
  let ran = false
  const done = withViewTransition(() => {
    ran = true
  })
  expect(ran).toBe(true)
  await expect(done).resolves.toBeUndefined()
})

test('with the API the update runs inside the stub, and the promise follows the transition', async () => {
  const events: string[] = []
  let finish: () => void = () => {}
  ;(document as Doc).startViewTransition = (callback: () => void | Promise<void>) => {
    events.push('stub enter')
    const updated = Promise.resolve(callback()).then(() => events.push('callback done'))
    const finished = new Promise<void>((resolve) => {
      finish = resolve
    }).then(() => events.push('finished'))
    return { updateCallbackDone: updated, ready: updated, finished }
  }
  const done = withViewTransition(() => {
    events.push('update')
  })
  expect(events).toEqual(['stub enter', 'update'])
  let settled = false
  void done.then(() => {
    settled = true
  })
  await Promise.resolve()
  expect(settled).toBe(false)
  finish()
  await done
  expect(events).toContain('finished')
  expect(settled).toBe(true)
})

test('an update that throws rejects the promise when the API is there', async () => {
  ;(document as Doc).startViewTransition = (callback: () => void | Promise<void>) => {
    const updated = Promise.resolve().then(callback)
    return { updateCallbackDone: updated, ready: updated, finished: updated }
  }
  await expect(
    withViewTransition(() => {
      throw new Error('boom')
    }),
  ).rejects.toThrow('boom')
})

/** The stand-in transitions not finished yet: each test ends them, so none keeps listening into the next test. */
const unfinished = new Set<() => void>()

afterEach(async () => {
  for (const finish of unfinished) finish()
  unfinished.clear()
  await settle()
  // A press drops a replay still waiting for its click (the first test presses without a click), as in the app.
  window.dispatchEvent(new Event('pointerdown'))
})

/**
 * A stand-in for the View Transitions API (jsdom has none): the update runs after the call returns, and a skip
 * finishes the transition once the update is done, as in a browser. With `holdReady` the animation does not start
 * (`ready` stays pending).
 */
function stubTransition({ holdReady = false } = {}) {
  const vt = { skips: 0, finish: () => {}, updated: Promise.resolve() }
  ;(document as Doc).startViewTransition = (callback: () => void | Promise<void>) => {
    const updated = Promise.resolve().then(callback)
    const ready = holdReady ? new Promise<void>(() => {}) : updated
    const finished = new Promise<void>((resolve) => {
      vt.finish = () => {
        unfinished.delete(vt.finish)
        resolve()
      }
    })
    unfinished.add(vt.finish)
    vt.updated = updated
    const skipTransition = (): void => {
      vt.skips++
      void updated.then(vt.finish)
    }
    return { updateCallbackDone: updated, ready, finished, skipTransition }
  }
  return vt
}

/** Lets the promise callbacks that wait on settled promises run. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

test('a press during a running transition skips it, so the screen at once shows the page the click lands on', async () => {
  const vt = stubTransition()
  const done = withViewTransition(() => {})
  await vt.updated
  await settle()
  // The update is done but the animation still runs. The press lands on <html> and does not bubble here: only a
  // listener in the capture phase sees it.
  document.documentElement.dispatchEvent(new Event('pointerdown'))
  expect(vt.skips).toBe(1)
  vt.finish()
  await done
  await settle()
  document.documentElement.dispatchEvent(new Event('pointerdown'))
  expect(vt.skips).toBe(1)
})

describe('mayReplay: whether a press lost to a page change may click the control under it in the final layout', () => {
  const press = { inMoved: false, sameBox: false, inEntering: false, elapsed: 100, travel: 760, enterAt: 400 }

  test('a control that stayed where it was seen gets the click (window buttons, the update pill)', () => {
    expect(mayReplay(press)).toBe(true)
  })

  test('a control inside a part that moved gets no click while it travels (the tabs, between PLAY and the others)', () => {
    expect(mayReplay({ ...press, inMoved: true, elapsed: 200 })).toBe(false)
    expect(mayReplay({ ...press, inMoved: true, elapsed: 759 })).toBe(false)
  })

  test('a control inside a part that moved gets the click once the travel is over (--dur-morph)', () => {
    expect(mayReplay({ ...press, inMoved: true, elapsed: 760 })).toBe(true)
    expect(mayReplay({ ...press, inMoved: true, elapsed: 900 })).toBe(true)
  })

  test('a control inside a part that moved gets the click when the press was inside its own box before and after', () => {
    expect(mayReplay({ ...press, inMoved: true, sameBox: true, elapsed: 200 })).toBe(true)
  })

  test('an unknown travel time refuses: only the same box lets a moved control get the click', () => {
    expect(mayReplay({ ...press, inMoved: true, travel: null, elapsed: 5000 })).toBe(false)
    expect(mayReplay({ ...press, inMoved: true, travel: null, sameBox: true })).toBe(true)
  })

  test('the incoming page gets no click before it is fairly visible, and gets it from then on', () => {
    expect(mayReplay({ ...press, inEntering: true, elapsed: 150 })).toBe(false)
    expect(mayReplay({ ...press, inEntering: true, elapsed: 399 })).toBe(false)
    expect(mayReplay({ ...press, inEntering: true, elapsed: 400 })).toBe(true)
    expect(mayReplay({ ...press, inEntering: true, elapsed: 900 })).toBe(true)
  })

  test('an unknown moment for the incoming page refuses', () => {
    expect(mayReplay({ ...press, inEntering: true, enterAt: null, elapsed: 5000 })).toBe(false)
  })
})

test('durationMs reads a CSS time in ms or s; none or one that does not read is null', () => {
  expect(durationMs('240ms')).toBe(240)
  expect(durationMs(' 0.24s ')).toBe(240)
  expect(durationMs('1.5s')).toBe(1500)
  expect(durationMs('')).toBeNull()
  expect(durationMs('soon')).toBeNull()
  expect(durationMs('240')).toBeNull()
  expect(durationMs('1.2.3ms')).toBeNull()
})

test('tokens.css defines the times a replay reads, each a time durationMs reads', () => {
  const tokens = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../styles/tokens.css'), 'utf8')
  for (const name of ['--dur-page-in-delay', '--dur-page-in', '--dur-morph']) {
    const value = new RegExp(`${name}:\\s*([^;]+);`).exec(tokens)?.[1]
    expect(value, name).toBeDefined()
    expect(durationMs(value ?? ''), name).not.toBeNull()
  }
})

describe('a press lost to a page change clicks the control under it in the final layout, when that is what was seen', () => {
  type Point = [number, number]
  type Box = { left: number; top: number; width: number; height: number }
  const listeners: [string, EventListener][] = []

  afterEach(() => {
    document.body.replaceChildren()
    delete (document as { elementFromPoint?: unknown }).elementFromPoint
    for (const name of ['--dur-page-in-delay', '--dur-page-in', '--dur-morph'])
      document.documentElement.style.removeProperty(name)
    for (const [type, listener] of listeners.splice(0)) document.removeEventListener(type, listener)
    vi.restoreAllMocks()
  })

  /**
   * The final layout: the tabs (marked as moving), the incoming page with its PLAY button, a window button, a
   * checkbox. Each element placed has a box; the stand-in for elementFromPoint returns the last placed one under a point.
   */
  function layout() {
    const clicked: string[] = []
    const placed: [Element, () => Box][] = []
    const place = <E extends Element>(element: E, box: () => Box): E => {
      element.getBoundingClientRect = () => {
        const b = box()
        return { ...b, x: b.left, y: b.top, right: b.left + b.width, bottom: b.top + b.height } as DOMRect
      }
      placed.push([element, box])
      return element
    }
    ;(document as { elementFromPoint?: unknown }).elementFromPoint = (x: number, y: number) => {
      for (const [element, box] of [...placed].reverse()) {
        const b = box()
        const inside = x >= b.left && x <= b.left + b.width && y >= b.top && y <= b.top + b.height
        if (element.isConnected && inside) return element
      }
      return document.documentElement
    }
    const control = <K extends keyof HTMLElementTagNameMap>(parent: HTMLElement, tag: K, name: string) => {
      const element = document.createElement(tag)
      element.textContent = name
      element.addEventListener('click', () => clicked.push(name))
      parent.append(element)
      return element
    }
    let tabsLeft = 78
    const tabsBox = (): Box => ({ left: tabsLeft, top: 0, width: 320, height: 58 })
    const tabs = place(document.createElement('div'), tabsBox)
    tabs.dataset.vtMoves = ''
    const page = document.createElement('div')
    page.dataset.vtEnters = ''
    document.body.append(tabs, page)
    // The console tab fills the tab list.
    const tab = place(control(tabs, 'button', 'console'), tabsBox)
    tab.setAttribute('role', 'tab')
    const play = place(control(page, 'button', 'play'), () => ({ left: 400, top: 380, width: 200, height: 40 }))
    // The press finds the control from the part of it under the pointer.
    place(play.appendChild(document.createElement('span')), () => ({ left: 450, top: 390, width: 100, height: 20 }))
    const close = place(control(document.body, 'button', 'close'), () => ({ left: 960, top: 0, width: 80, height: 58 }))
    const box = place(document.createElement('input'), () => ({ left: 590, top: 290, width: 20, height: 20 }))
    box.type = 'checkbox'
    document.body.append(box)
    const points = { tab: [300, 20], play: [500, 400], close: [1000, 20], box: [600, 300] } satisfies Record<
      string,
      Point
    >
    return { clicked, points, tabs, tab, close, box, place, control, moveTabsTo: (left: number) => (tabsLeft = left) }
  }

  let now = 1000
  /** A page change whose animation has started (its update done) at `now`. */
  async function pageChange(update: () => void = () => {}, options: { holdReady?: boolean } = {}) {
    vi.spyOn(performance, 'now').mockImplementation(() => now)
    const vt = stubTransition(options)
    const done = withViewTransition(update)
    await vt.updated
    await settle()
    return { vt, done }
  }

  // During the animation the browser hit-tests nothing captured: the press, then the click, land on <html>.
  const press = ([x, y]: Point): void => {
    document.documentElement.dispatchEvent(new PointerEvent('pointerdown', { clientX: x, clientY: y, bubbles: true }))
  }
  const release = ([x, y]: Point, at: Element = document.documentElement): void => {
    at.dispatchEvent(new MouseEvent('click', { clientX: x, clientY: y, bubbles: true, cancelable: true }))
  }

  test('a window button gets the click, and the click on <html> itself goes no further', async () => {
    const l = layout()
    const seen: EventTarget[] = []
    const onclick: EventListener = (event) => seen.push(event.target as EventTarget)
    document.addEventListener('click', onclick)
    listeners.push(['click', onclick])
    const { vt } = await pageChange()
    now += 100
    press(l.points.close)
    release(l.points.close)
    expect(vt.skips).toBe(1)
    expect(l.clicked).toEqual(['close'])
    expect(seen).toEqual([l.close])
  })

  test('a control inside a part that moved does not get it (the tabs, between PLAY and another page)', async () => {
    const l = layout()
    await pageChange(() => l.moveTabsTo(0))
    now += 200
    // Inside the tab where it ends, not where it was.
    press([40, 20])
    release([40, 20])
    expect(l.clicked).toEqual([])
  })

  test('a control inside a part that kept its place (within 1 px) gets it (the tabs, between two other pages)', async () => {
    const l = layout()
    await pageChange(() => l.moveTabsTo(78.6))
    now += 200
    // Inside the tab where it ends, a fraction of a pixel past where it was.
    press([398.3, 20])
    release([398.3, 20])
    expect(l.clicked).toEqual(['console'])
  })

  test('a move of 2 px counts as moved: a press inside the tab only where it ends gets no click while it travels', async () => {
    document.documentElement.style.setProperty('--dur-morph', '760ms')
    const l = layout()
    await pageChange(() => l.moveTabsTo(80))
    now += 200
    press([399, 20])
    release([399, 20])
    expect(l.clicked).toEqual([])
  })

  test('a tab press inside the same tab before and after the update gets the click while the tabs travel', async () => {
    document.documentElement.style.setProperty('--dur-morph', '760ms')
    const l = layout()
    await pageChange(() => l.moveTabsTo(0))
    now += 200
    // The tab spans 78-398 before and 0-320 after.
    press([300, 20])
    release([300, 20])
    expect(l.clicked).toEqual(['console'])
  })

  test('a tab press after the travel (--dur-morph) gets the click, wherever the tab was (the change to PLAY lasts longer)', async () => {
    document.documentElement.style.setProperty('--dur-morph', '760ms')
    const l = layout()
    const first = await pageChange(() => l.moveTabsTo(0))
    now += 700
    press([40, 20])
    release([40, 20])
    expect(l.clicked).toEqual([])
    first.vt.finish()
    await first.done
    l.moveTabsTo(78)
    await pageChange(() => l.moveTabsTo(0))
    now += 900
    press([40, 20])
    release([40, 20])
    expect(l.clicked).toEqual(['console'])
  })

  test('without --dur-morph a moved tab gets the click only from its own box (an unknown time refuses)', async () => {
    const l = layout()
    await pageChange(() => l.moveTabsTo(0))
    now += 5000
    press([40, 20])
    release([40, 20])
    expect(l.clicked).toEqual([])
  })

  test('a tab list replaced during the update counts as moved: its new tab waits for the end of the travel', async () => {
    document.documentElement.style.setProperty('--dur-morph', '760ms')
    const l = layout()
    const replace = (): void => {
      const tabs = l.place(document.createElement('div'), () => ({ left: 78, top: 0, width: 320, height: 58 }))
      tabs.dataset.vtMoves = ''
      document.body.replaceChild(tabs, document.querySelector('[data-vt-moves]') as Element)
      l.place(l.control(tabs, 'button', 'new console'), () => ({ left: 78, top: 0, width: 320, height: 58 }))
    }
    const first = await pageChange(replace)
    now += 200
    press(l.points.tab)
    release(l.points.tab)
    expect(l.clicked).toEqual([])
    first.vt.finish()
    await first.done
    await pageChange(replace)
    now += 900
    press(l.points.tab)
    release(l.points.tab)
    expect(l.clicked).toEqual(['new console'])
  })

  test('the incoming page gets it once fairly visible: its delay and a third of its fade-in (240 + 480 / 3 ms)', async () => {
    document.documentElement.style.setProperty('--dur-page-in-delay', '240ms')
    document.documentElement.style.setProperty('--dur-page-in', '480ms')
    const l = layout()
    const first = await pageChange()
    now += 300
    press(l.points.play)
    release(l.points.play)
    expect(l.clicked).toEqual([])
    first.vt.finish()
    await first.done
    await pageChange()
    now += 420
    press(l.points.play)
    release(l.points.play)
    expect(l.clicked).toEqual(['play'])
  })

  test('without the page tokens the incoming page gets no click (an unknown moment refuses)', async () => {
    document.documentElement.style.setProperty('--dur-page-in-delay', '240ms')
    const l = layout()
    await pageChange()
    now += 5000
    press(l.points.play)
    release(l.points.play)
    expect(l.clicked).toEqual([])
  })

  test('a release over another control clicks nothing, as a press slid off a button', async () => {
    const l = layout()
    await pageChange()
    press(l.points.close)
    release(l.points.tab)
    expect(l.clicked).toEqual([])
  })

  test('a click that reached its control itself is left alone: a checkbox is ticked once, not twice', async () => {
    const l = layout()
    await pageChange()
    press(l.points.box)
    release(l.points.box, l.box)
    expect(l.box.checked).toBe(true)
  })

  test('one press gives one click at most: a later click on <html> clicks nothing', async () => {
    const l = layout()
    await pageChange()
    press(l.points.close)
    release(l.points.close)
    release(l.points.close)
    expect(l.clicked).toEqual(['close'])
  })

  test('a press after the page change ended is not replayed', async () => {
    const l = layout()
    const { vt, done } = await pageChange()
    vt.finish()
    await done
    await settle()
    press(l.points.close)
    release(l.points.close)
    expect(vt.skips).toBe(0)
    expect(l.clicked).toEqual([])
  })

  /** A free spot of the layout for one more control. */
  const spot: Point = [150, 520]
  const spotBox = (): Box => ({ left: 100, top: 500, width: 100, height: 40 })

  test('a click lost to a parent that is not a control (the frame) is replayed too', async () => {
    const l = layout()
    await pageChange()
    press(l.points.close)
    release(l.points.close, document.body)
    expect(l.clicked).toEqual(['close'])
  })

  test.each(['input', 'select', 'textarea'] as const)('a replayed %s also gets the focus', async (tag) => {
    const l = layout()
    const field = l.place(l.control(document.body, tag, tag), spotBox)
    await pageChange()
    press(spot)
    release(spot)
    expect(l.clicked).toEqual([tag])
    expect(document.activeElement).toBe(field)
  })

  const KINDS: [string, () => HTMLElement][] = [
    ['a button', () => document.createElement('button')],
    ['a checkbox', () => Object.assign(document.createElement('input'), { type: 'checkbox' })],
    ['a text field', () => document.createElement('input')],
    ['a label', () => document.createElement('label')],
    ['a link', () => Object.assign(document.createElement('a'), { href: '#replayed' })],
    ['a select', () => document.createElement('select')],
    ...['tab', 'button', 'switch', 'radio', 'checkbox'].map((role): [string, () => HTMLElement] => [
      `role=${role}`,
      () => {
        const element = document.createElement('div')
        element.setAttribute('role', role)
        return element
      },
    ]),
  ]

  test.each(KINDS)('%s is a control that gets the click', async (name, make) => {
    const l = layout()
    const element = l.place(make(), spotBox)
    element.addEventListener('click', () => l.clicked.push(name))
    document.body.append(element)
    await pageChange()
    press(spot)
    release(spot)
    expect(l.clicked).toEqual([name])
  })

  test('a plain element and a link without an address are not controls: nothing is clicked', async () => {
    const l = layout()
    for (const element of [document.createElement('div'), document.createElement('a')]) {
      l.place(element, spotBox)
      element.addEventListener('click', () => l.clicked.push(element.tagName))
      document.body.append(element)
      const { vt, done } = await pageChange()
      press(spot)
      release(spot)
      vt.finish()
      await done
      element.remove()
    }
    expect(l.clicked).toEqual([])
  })

  test('the next press drops a replay whose click never came (a right press, a release off the window)', async () => {
    const l = layout()
    await pageChange()
    press(l.points.close)
    await settle()
    press(l.points.close)
    release(l.points.close)
    expect(l.clicked).toEqual([])
  })

  test('a press before the animation started counts as at its start: the incoming page gets no click', async () => {
    document.documentElement.style.setProperty('--dur-page-in-delay', '240ms')
    document.documentElement.style.setProperty('--dur-page-in', '480ms')
    const l = layout()
    await pageChange(() => {}, { holdReady: true })
    now += 5000
    press(l.points.play)
    release(l.points.play)
    expect(l.clicked).toEqual([])
  })
})
