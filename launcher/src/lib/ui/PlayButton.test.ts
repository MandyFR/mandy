import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { tick } from 'svelte'
import { compile } from 'svelte/compiler'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { i18n, LANGS, t, type MessageId } from '../i18n/index.svelte'
import type { PlayScreen } from '../state/playScreen'
import PlayButton, { COMPACT, FULL, cutPath, ringSides } from './PlayButton.svelte'

const SCREENS: PlayScreen[] = [
  'first-run',
  'update-ready',
  'ready',
  'first-start',
  'new-driver',
  'compiling-shaders',
  'compiling-pipelines',
  'starting',
  'playing',
  'stopping',
  'failed',
]

afterEach(() => i18n.setLang('en'))

function setup(screen: PlayScreen, progress: number | null = null, disabled = false) {
  const onplay = vi.fn()
  const onstop = vi.fn()
  const view = render(PlayButton, { props: { screen, progress, disabled, onplay, onstop } })
  return { onplay, onstop, ...view }
}

describe('label', () => {
  test('ready is named by play.button.ready', () => {
    setup('ready')
    expect(t('play.button.ready')).toBe('PLAY')
    expect(screen.getByRole('button', { name: t('play.button.ready') })).toBeInTheDocument()
  })

  test.each(SCREENS)('%s has a label in every language, none of them the bare id (ids use _ for -)', (name) => {
    for (const lang of LANGS) {
      i18n.setLang(lang)
      const id = `play.button.${name.replace('-', '_')}` as MessageId
      const text = t(id, { pct: 7 })
      expect(text, `${lang} ${id}`).not.toBe(id)
      expect(text.trim().length).toBeGreaterThan(0)
    }
  })

  test('French labels', () => {
    i18n.setLang('fr')
    expect(t('play.button.ready')).toBe('JOUER')
    expect(t('play.button.starting')).toBe('LANCEMENT')
    expect(t('play.button.playing')).toBe('ARRÊTER')
    expect(t('play.button.compiling_shaders', { pct: 42 })).toBe('COMPILATION 42\u00a0%')
  })

  test('the label of a compiling screen carries the percentage', () => {
    setup('compiling-pipelines', 0.43)
    expect(screen.getByRole('button')).toHaveTextContent('COMPILING 43%')
  })

  test('a compiling screen without a progress shows no percentage', () => {
    setup('compiling-shaders', null)
    expect(screen.getByRole('button')).toHaveTextContent(/^COMPILING$/)
  })
})

describe('the label stays inside the button', () => {
  /*
   * jsdom lays nothing out. Here the label's room (the content box) is 244 px, as Edge measures it, and a character of
   * the label is 14.64 px wide at the full size, scaled by the label's --label-fit: "COMPILATION 100 %" and
   * "KOMPILIEREN 100 %" (17 characters) are then 248.9 px, the 4-5 px Edge found inside the padding. An element's text
   * is its own, or the text it is a measure of (data-text).
   */
  const ROOM = 244
  const CHAR = 14.64
  const fitOf = (el: Element) => Number((el as HTMLElement).style.getPropertyValue('--label-fit') || '1')
  const width = (el: Element) => (el.textContent || el.getAttribute('data-text') || '').length * CHAR * fitOf(el)

  function layout(): void {
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (this: HTMLElement) {
      return this.classList.contains('lbl') ? ROOM : 0
    })
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (this: HTMLElement) {
      return Math.ceil(width(this))
    })
    vi.spyOn(HTMLElement.prototype, 'scrollWidth', 'get').mockImplementation(function (this: HTMLElement) {
      return Math.ceil(width(this))
    })
  }
  afterEach(() => vi.restoreAllMocks())

  const label = () => screen.getByRole('button').querySelector('.t:not([aria-hidden])') as HTMLElement

  test.each([
    // jest-dom reads the no-break space before % as a space.
    ['fr', 'COMPILATION 100 %'],
    ['de', 'KOMPILIEREN 100 %'],
  ] as const)('%s: a compile at 100 %% fits the room', async (lang, text) => {
    i18n.setLang(lang)
    layout()
    setup('compiling-shaders', 1)
    expect(label()).toHaveTextContent(text)
    await waitFor(() => expect(width(label())).toBeLessThanOrEqual(ROOM))
    expect(width(label())).toBeGreaterThan(ROOM * 0.97)
  })

  test('the size is the one 100 % needs from the start of the compile: it does not jump as the percentage grows', async () => {
    i18n.setLang('fr')
    layout()
    const { rerender } = setup('compiling-shaders', 0.05)
    await waitFor(() => expect(fitOf(label())).toBeLessThan(1))
    const early = fitOf(label())
    await rerender({ screen: 'compiling-shaders', progress: 1, disabled: false, onplay: () => {}, onstop: () => {} })
    await tick()
    expect(fitOf(label())).toBe(early)
  })

  test('a label with room keeps the full size (English, and PLAY)', async () => {
    layout()
    const { rerender } = setup('compiling-shaders', 1)
    await tick()
    await tick()
    expect(fitOf(label())).toBe(1)
    await rerender({ screen: 'ready', progress: null, disabled: false, onplay: () => {}, onstop: () => {} })
    await tick()
    expect(fitOf(label())).toBe(1)
  })
})

describe('click', () => {
  test('ready: onplay', async () => {
    const { onplay, onstop } = setup('ready')
    await userEvent.setup().click(screen.getByRole('button'))
    expect(onplay).toHaveBeenCalledOnce()
    expect(onstop).not.toHaveBeenCalled()
  })

  test.each<PlayScreen>(['update-ready', 'first-start', 'new-driver', 'failed'])('%s: onplay', async (name) => {
    const { onplay, onstop } = setup(name)
    await userEvent.setup().click(screen.getByRole('button'))
    expect(onplay).toHaveBeenCalledOnce()
    expect(onstop).not.toHaveBeenCalled()
  })

  test.each<PlayScreen>(['playing', 'starting', 'compiling-shaders', 'compiling-pipelines'])(
    '%s: onstop',
    async (name) => {
      const { onplay, onstop } = setup(name, 0.5)
      await userEvent.setup().click(screen.getByRole('button'))
      expect(onstop).toHaveBeenCalledOnce()
      expect(onplay).not.toHaveBeenCalled()
    },
  )

  test.each<PlayScreen>(['first-run', 'stopping'])('%s: disabled, no callback', async (name) => {
    const { onplay, onstop } = setup(name)
    const button = screen.getByRole('button')
    expect(button).toBeDisabled()
    await userEvent.setup().click(button)
    expect(onplay).not.toHaveBeenCalled()
    expect(onstop).not.toHaveBeenCalled()
  })

  // PLAY says Starting from the press, so the second click of a double click would land on Starting and stop the run.
  test('a stop pressed within 500 ms of the start press is ignored; from 500 ms on it stops', async () => {
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000)
    const { onplay, onstop, rerender } = setup('ready')
    const button = screen.getByRole('button')
    await fireEvent.click(button)
    expect(onplay).toHaveBeenCalledOnce()
    await rerender({ screen: 'starting' })
    now.mockReturnValue(1499)
    await fireEvent.click(button)
    expect(onstop).not.toHaveBeenCalled()
    now.mockReturnValue(1500)
    await fireEvent.click(button)
    expect(onstop).toHaveBeenCalledOnce()
    now.mockRestore()
  })

  test('the disabled prop disables a ready button', async () => {
    const { onplay } = setup('ready', null, true)
    expect(screen.getByRole('button')).toBeDisabled()
    await userEvent.setup().click(screen.getByRole('button'))
    expect(onplay).not.toHaveBeenCalled()
  })
})

describe('progress', () => {
  // The children of a button are presentational: a progressbar inside it is invisible to a screen reader. The
  // percentage is in the button's name instead, and the ring is decoration.
  test('0.42 is in the name of the button; the ring inside it is not a progressbar', () => {
    const { container } = setup('compiling-shaders', 0.42)
    expect(screen.getByRole('button', { name: 'COMPILING 42%' })).toBeInTheDocument()
    expect(screen.queryByRole('progressbar')).not.toBeInTheDocument()
    expect(container.querySelector('svg.ring')).toHaveAttribute('aria-hidden', 'true')
    expect(container.querySelector('[aria-valuenow]')).toBeNull()
  })

  test('no progress, no progressbar; a ready button has none either', () => {
    setup('compiling-shaders', null)
    expect(screen.queryByRole('progressbar')).not.toBeInTheDocument()
  })

  test('ready ignores a progress value', () => {
    setup('ready', 0.5)
    expect(screen.queryByRole('progressbar')).not.toBeInTheDocument()
  })

  test('the fill follows the progress, clamped to 0..1', async () => {
    const { rerender, onplay, onstop } = setup('compiling-shaders', 0.42)
    const button = screen.getByRole('button')
    expect(button.style.getPropertyValue('--p')).toBe('0.42')
    await rerender({ screen: 'compiling-shaders', progress: 3, disabled: false, onplay, onstop })
    expect(button.style.getPropertyValue('--p')).toBe('1')
    await rerender({ screen: 'compiling-shaders', progress: -1, disabled: false, onplay, onstop })
    expect(button.style.getPropertyValue('--p')).toBe('0')
  })
})

describe('ring highlight', () => {
  const runs = () => document.querySelectorAll('.run')

  test('a ready button runs the highlight as a loop animation', () => {
    setup('ready')
    expect(runs()).toHaveLength(1)
    expect(runs()[0]).toHaveClass('loop')
  })

  test.each<PlayScreen>(['compiling-shaders', 'starting', 'playing', 'stopping', 'first-run'])(
    '%s: no highlight',
    (name) => {
      setup(name, 0.5)
      expect(document.querySelectorAll('.run.loop')).toHaveLength(0)
    },
  )

  test('a disabled ready button has no highlight', () => {
    setup('ready', null, true)
    expect(document.querySelectorAll('.run.loop')).toHaveLength(0)
  })

  test('the starting fill breathes as a loop', () => {
    setup('starting')
    expect(document.querySelector('.fill')).toHaveClass('loop')
  })
})

/*
 * The mockup's highlight (sunrise-v10.html, `.ring .run`): a white dash, 7 % of the outline (`stroke-dasharray: 7 93`
 * on `pathLength="100"`), with a white glow (`drop-shadow(0 0 3px rgba(255,255,255,.9))`), that runs once round the
 * whole outline from the path's first point, clockwise: 8 s cycle, moving from 0 to 38 % with ease-io, opacity 0 -> 1
 * by 4 %, 1 until 34 %, 0 at 38 %, first run after 2 s. The mockup animates stroke-dashoffset (a repaint every frame);
 * here every side of the outline has its own copy of the dash, moved along that side with transform only and cut to a
 * band round the side, so the dash bends round the corners as the mockup's does.
 */
describe('ring run: the mockup dash, once round the whole outline', () => {
  const INSET = 0.75
  const W = 320
  const H = 76
  /** The corner cut of the outline at the ring's inset, as cutPath rounds it. */
  const CUT = +(16 - INSET * (2 - Math.SQRT2)).toFixed(2)
  /** The outline's length: two long sides, two short ones, two cut corners. */
  const LAP = 2 * (W - 2 * INSET - CUT) + 2 * (H - 2 * INSET - CUT) + 2 * Math.SQRT2 * CUT

  type Point = [number, number]
  type Side = ReturnType<typeof ringSides>[number]
  const rad = (deg: number) => (deg * Math.PI) / 180
  /** A point of a side, `along` px from its start and `out` px outwards (the outward normal of a clockwise outline). */
  const at = (side: Side, along: number, out = 0): Point => {
    const [cx, cy] = [Math.cos(rad(side.angle)), Math.sin(rad(side.angle))]
    return [side.x + cx * along + cy * out, side.y + cy * along - cx * out]
  }
  const distanceToLine = (p: Point, side: Side): number => {
    const [cx, cy] = [Math.cos(rad(side.angle)), Math.sin(rad(side.angle))]
    return Math.abs((p[0] - side.x) * cy - (p[1] - side.y) * cx)
  }
  /** Even-odd ray test. */
  const inside = (poly: Point[], [x, y]: Point): boolean => {
    let hit = false
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
      const [xi, yi] = poly[i] as Point
      const [xj, yj] = poly[j] as Point
      if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) hit = !hit
    }
    return hit
  }
  const points = (text: string | null): Point[] =>
    (text ?? '')
      .trim()
      .split(/\s+/)
      .map((pair) => pair.split(',').map(Number) as Point)

  describe('geometry', () => {
    test("six sides, end to end, from the outline's first point clockwise, as long as the outline", () => {
      const sides = ringSides(INSET, 14)
      expect(sides).toHaveLength(6)
      const first = sides[0] as Side
      expect(cutPath(INSET).startsWith(`M${first.x},${first.y} `)).toBe(true)
      expect(first.angle).toBe(0)
      let from = 0
      sides.forEach((side, k) => {
        const next = sides[(k + 1) % sides.length] as Side
        expect(side.from, `side ${k} starts`).toBeCloseTo(from, 6)
        const [ex, ey] = at(side, side.length)
        expect(ex, `side ${k} ends where ${k + 1} starts`).toBeCloseTo(next.x, 2)
        expect(ey, `side ${k} ends where ${k + 1} starts`).toBeCloseTo(next.y, 2)
        from += side.length
      })
      expect(from).toBeCloseTo(LAP, 2)
    })

    test("each side's band holds that side and a glow's reach either side of it, and no other side", () => {
      const sides = ringSides(INSET, 14)
      sides.forEach((side, k) => {
        sides.forEach((other, j) => {
          for (const out of [-8, 0, 8]) {
            const p = at(other, other.length / 2, out)
            expect(inside(side.band, p), `band ${k}, middle of side ${j}, ${out} px out`).toBe(j === k)
          }
        })
      })
    })

    test("neighbouring bands meet on their corner's bisector: a dash turning the corner is neither cut nor doubled", () => {
      const sides = ringSides(INSET, 14)
      sides.forEach((side, k) => {
        const next = sides[(k + 1) % sides.length] as Side
        // A band is [start outside, end outside, end inside, start inside].
        expect(side.band[1], `corner ${k} outside`).toEqual(next.band[0])
        expect(side.band[2], `corner ${k} inside`).toEqual(next.band[3])
        for (const p of [side.band[1], side.band[2]] as Point[]) {
          expect(distanceToLine(p, side), `corner ${k}`).toBeCloseTo(14, 1)
          expect(distanceToLine(p, next), `corner ${k}`).toBeCloseTo(14, 1)
        }
      })
    })
  })

  describe('drawing', () => {
    const tracks = () => [...document.querySelectorAll('.run .track')]

    test('a ready button has the dash on every side, each moving along its side inside its own band', () => {
      const { container } = setup('ready')
      const sides = ringSides(INSET, 14)
      expect(tracks()).toHaveLength(sides.length)
      tracks().forEach((track, k) => {
        const side = sides[k] as Side
        expect(track).toHaveClass('loop')
        // The track's frame: x is the length along the outline from its first point, y the depth into the button
        // from its edge (the ring's centre line is 0.75 deep).
        const frame = /^translate\(([-\d.]+) ([-\d.]+)\) rotate\(([-\d.]+)\) translate\(([-\d.]+) 0\)$/.exec(
          track.parentElement?.getAttribute('transform') ?? '',
        )
        expect(frame, `side ${k} frame`).not.toBeNull()
        const [tx, ty, deg, shift] = (frame ?? []).slice(1).map(Number) as [number, number, number, number]
        const [s, depth] = [side.from + side.length / 2 + shift, INSET]
        const [mx, my] = at(side, side.length / 2)
        const [c, n] = [Math.cos(rad(deg)), Math.sin(rad(deg))]
        expect(tx + c * s - n * depth, `side ${k} middle x`).toBeCloseTo(mx, 2)
        expect(ty + n * s + c * depth, `side ${k} middle y`).toBeCloseTo(my, 2)
        // A straight side's frame sits on the button's edge, on whole pixels: the moved layer is drawn without a
        // sub-pixel shift across the dash, which would spread its 1.5 px over two dim rows (the mockup's is crisp).
        if (deg % 90 === 0) expect(deg % 180 === 0 ? ty : tx, `side ${k} edge`).toSatisfy(Number.isInteger)
        // The band the track is cut to.
        const ref = /^url\(#(.+)\)$/.exec(track.closest('[clip-path]')?.getAttribute('clip-path') ?? '')?.[1] ?? ''
        const band = points(container.querySelector(`[id="${ref}"] polygon`)?.getAttribute('points') ?? null)
        expect(band, `side ${k} band`).toEqual(side.band)
      })
    })

    test('the dash is 7 % of the outline and starts at its first point; the first side holds it a lap back, where the run ends', () => {
      setup('ready')
      expect(tracks()).toHaveLength(6)
      tracks().forEach((track, k) => {
        const dashes = [...track.querySelectorAll('rect.dash')].map((r) =>
          ['x', 'y', 'width', 'height'].map((a) => Number(r.getAttribute(a))),
        )
        const want = k === 0 ? [0, -LAP] : [0]
        expect(dashes, `side ${k}`).toHaveLength(want.length)
        dashes.forEach(([x, y, w, h], i) => {
          expect(x, `side ${k} dash ${i} x`).toBeCloseTo(want[i] as number, 1)
          expect(w, `side ${k} dash ${i} length`).toBeCloseTo(0.07 * LAP, 1)
          // On the ring's stroke: from the button's edge, 1.5 px in.
          expect([y, h], `side ${k} dash ${i}`).toEqual([0, 1.5])
        })
      })
    })

    test.each<PlayScreen>(['compiling-shaders', 'starting', 'playing', 'stopping', 'first-run'])(
      '%s: no dash',
      (name) => {
        setup(name, 0.5)
        expect(document.querySelectorAll('.run, .track, .dash')).toHaveLength(0)
      },
    )
  })

  describe('with the stylesheets', () => {
    const here = dirname(fileURLToPath(import.meta.url))
    const file = resolve(here, 'PlayButton.svelte')
    const read = (path: string) => readFileSync(resolve(here, path), 'utf8')
    let unstyle = () => {}
    afterEach(() => {
      unstyle()
      delete document.documentElement.dataset.motion
    })

    /**
     * Renders a ready button with tokens.css, base.css and the component's own stylesheet in the document, compiled
     * with the scoping class the rendered button carries. jsdom matches only `prefers-reduced-motion: no-preference`:
     * for a player who asked for reduced motion, base.css's reduce block is loaded under that condition instead.
     */
    function styledReady({ reducedMotion = false } = {}): { css: string; animated: Element[] } {
      setup('ready')
      const button = screen.getByRole('button')
      const scope = [...button.classList].find((c) => /^(svelte|s)-/.test(c)) ?? ''
      expect(scope).not.toBe('')
      const css =
        compile(readFileSync(file, 'utf8'), {
          filename: file,
          css: 'external',
          generate: 'client',
          cssHash: () => scope,
        }).css?.code ?? ''
      let base = read('../../styles/base.css')
      if (reducedMotion) {
        const flipped = base.replace('(prefers-reduced-motion: reduce)', '(prefers-reduced-motion: no-preference)')
        expect(flipped).not.toBe(base)
        base = flipped
      }
      const style = document.head.appendChild(document.createElement('style'))
      style.textContent = [read('../../styles/tokens.css'), base, css].join('\n')
      unstyle = () => style.remove()
      return { css, animated: [...document.querySelectorAll('.run, .run .track')] }
    }

    /** The frames of `@keyframes name` in `css`, as offset -> declarations. */
    function keyframes(css: string, name: string): Record<string, Record<string, string>> {
      const head = new RegExp(`@keyframes\\s+${name}\\s*\\{`).exec(css)
      expect(head, `@keyframes ${name}`).not.toBeNull()
      let end = (head?.index ?? 0) + (head?.[0].length ?? 0)
      const start = end
      for (let depth = 1; depth > 0 && end < css.length; end++) {
        if (css[end] === '{') depth++
        else if (css[end] === '}') depth--
      }
      const body = css.slice(start, end - 1)
      const frames: Record<string, Record<string, string>> = {}
      for (const [, offsets, decls] of body.matchAll(/([\d.%,\s]+|from|to)\{([^{}]*)\}/g)) {
        const parsed = Object.fromEntries(
          (decls ?? '')
            .split(';')
            .filter((d) => d.includes(':'))
            .map((d) => [d.slice(0, d.indexOf(':')).trim(), d.slice(d.indexOf(':') + 1).trim()]),
        )
        for (const offset of (offsets ?? '').split(',')) frames[offset.trim()] = { ...frames[offset.trim()], ...parsed }
      }
      return frames
    }
    /** The keyframes' name as the source writes it (the compiler prefixes the component's scope). */
    const sourceName = (name: string) => name.replace(/^(svelte|s)-[\w-]*?-(?=loop-)/, '')

    test('the run and every track animate under loop-* keyframes that move only opacity and transform', () => {
      const { css, animated } = styledReady()
      expect(animated).toHaveLength(7)
      for (const el of animated) {
        expect(el).toHaveClass('loop')
        const name = getComputedStyle(el).animationName
        expect(sourceName(name), `${el.getAttribute('class')}`).toMatch(/^loop-/)
        const props = new Set(Object.values(keyframes(css, name)).flatMap((frame) => Object.keys(frame)))
        expect(props.size).toBeGreaterThan(0)
        for (const prop of props) expect(['opacity', 'transform'], `${name}: ${prop}`).toContain(prop)
      }
    })

    test("one lap of the outline per cycle, with the mockup's timing: 8 s, moving 0-38 % with ease-io, from 2 s", () => {
      const { css, animated } = styledReady()
      const [run, ...rest] = animated as [Element, ...Element[]]
      expect(rest).toHaveLength(6)
      expect(parseFloat(getComputedStyle(run).getPropertyValue('--ring-lap'))).toBeCloseTo(LAP, 1)
      for (const el of animated) {
        const style = getComputedStyle(el)
        expect(
          [style.animationDuration, style.animationTimingFunction, style.animationDelay, style.animationIterationCount],
          `${el.getAttribute('class')}`,
        ).toEqual(['8s', 'cubic-bezier(0.77, 0, 0.175, 1)', '2s', 'infinite'])
      }
      const lap = keyframes(css, getComputedStyle(rest[0] as Element).animationName)
      expect(lap).toEqual({
        '0%': { transform: 'translateX(0)' },
        '38%': { transform: 'translateX(var(--ring-lap))' },
        '100%': { transform: 'translateX(var(--ring-lap))' },
      })
      const fade = keyframes(css, getComputedStyle(run).animationName)
      expect(fade).toEqual({
        '0%': { opacity: '0' },
        '4%': { opacity: '1' },
        '34%': { opacity: '1' },
        '38%': { opacity: '0' },
        '100%': { opacity: '0' },
      })
    })

    test('the dash glows as in the mockup, a white drop-shadow drawn with the dash (never animated itself)', () => {
      styledReady()
      const dashes = [...document.querySelectorAll('.run .dash')]
      expect(dashes).toHaveLength(7)
      for (const dash of dashes) {
        const style = getComputedStyle(dash)
        expect(style.filter.replace(/\s+/g, ' ')).toMatch(
          /^drop-shadow\((0(px)? 0(px)? 3px rgba\(255, 255, 255, 0\.9\)|rgba\(255, 255, 255, 0\.9\) 0(px)? 0(px)? 3px)\)$/,
        )
        expect(style.animationName).toBe('none')
      }
    })

    test('motion off pauses the run and every track (base.css)', () => {
      const { animated } = styledReady()
      expect(animated).toHaveLength(7)
      for (const el of animated) expect(getComputedStyle(el).animationPlayState).toBe('running')
      document.documentElement.dataset.motion = 'off'
      for (const el of animated)
        expect(getComputedStyle(el).animationPlayState, `${el.getAttribute('class')}`).toBe('paused')
    })

    test('reduced motion takes the animation off the run and every track (base.css); the dash then stays unseen', () => {
      const { animated } = styledReady({ reducedMotion: true })
      expect(animated).toHaveLength(7)
      for (const el of animated) expect(getComputedStyle(el).animationName, `${el.getAttribute('class')}`).toBe('none')
      expect(getComputedStyle(animated[0] as Element).opacity).toBe('0')
    })
  })
})

describe('shape "Cut"', () => {
  test('inset 0: corner cut 16', () => {
    expect(cutPath(0)).toBe('M16,0 H320 V60 L304,76 H0 V16 Z')
  })

  test('the compact one of the bar has the same shape at its own size, the one its tokens give', () => {
    const tokens = readFileSync(resolve(process.cwd(), 'src', 'styles', 'tokens.css'), 'utf8')
    const px = (name: string) => Number(new RegExp(`--${name}: (\\d+)px`).exec(tokens)?.[1])
    expect([COMPACT.w, COMPACT.h]).toEqual([px('playbar-play-w'), px('playbar-play-h')])
    expect([FULL.w, FULL.h]).toEqual([px('play-w'), px('play-h')])
    expect(cutPath(0, COMPACT)).toBe('M12,0 H226 V36 L214,48 H0 V12 Z')
    const sides = ringSides(0, 1, COMPACT)
    expect(sides).toHaveLength(6)
    expect(sides[0]).toMatchObject({ x: 12, y: 0, angle: 0, length: 214 })
  })

  test('c = 16 - i * (2 - sqrt 2), 320 x 76', () => {
    const c = 16 - 0.75 * (2 - Math.SQRT2)
    expect(cutPath(0.75)).toBe(
      `M${+(0.75 + c).toFixed(2)},0.75 H319.25 V${+(75.25 - c).toFixed(2)} L${+(319.25 - c).toFixed(2)},75.25 H0.75 V${+(0.75 + c).toFixed(2)} Z`,
    )
  })
})
