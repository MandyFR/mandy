import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, test } from 'vitest'

/*
 * The background behind every page rests at one dim level, and a page change goes from dim to dim. During a View
 * Transition the scene and its shade are each drawn as an old and a new image; if the two images of a pair are not
 * fully opaque together the black window shows through (a dip), and if both stay fully drawn the shade doubles (a
 * dip); either ends with a jump back to the resting light when the transition ends.
 */

const stylesDir = dirname(fileURLToPath(import.meta.url))
const srcDir = resolve(stylesDir, '..')
const read = (path: string) => readFileSync(path, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')

/** Body of the block whose `{` is at `open` (exclusive of the braces). */
function blockBody(text: string, open: number): string {
  let depth = 0
  for (let i = open; i < text.length; i++) {
    if (text[i] === '{') depth++
    else if (text[i] === '}' && --depth === 0) return text.slice(open + 1, i)
  }
  throw new Error('unbalanced braces')
}

function declarations(body: string): Map<string, string> {
  const out = new Map<string, string>()
  for (const d of body.split(';')) {
    const at = d.indexOf(':')
    if (at > 0)
      out.set(
        d.slice(0, at).trim(),
        d
          .slice(at + 1)
          .trim()
          .replace(/\s+/g, ' '),
      )
  }
  return out
}

interface Css {
  rules: { selector: string; decls: Map<string, string> }[]
  keyframes: Map<string, Map<string, string>[]>
}

function parse(css: string): Css {
  const out: Css = { rules: [], keyframes: new Map() }
  let at = 0
  while (at < css.length) {
    const open = css.indexOf('{', at)
    if (open < 0) break
    const prelude = css.slice(at, open).trim()
    const body = blockBody(css, open)
    at = open + body.length + 2
    const frames = /^@keyframes\s+([\w-]+)/.exec(prelude)
    if (frames)
      out.keyframes.set(
        frames[1] ?? '',
        [...body.matchAll(/\{([^{}]*)\}/g)].map((m) => declarations(m[1] ?? '')),
      )
    else if (!prelude.startsWith('@'))
      out.rules.push({ selector: prelude.replace(/\s+/g, ' '), decls: declarations(body) })
  }
  return out
}

const style = (svelte: string) => /<style[^>]*>([\s\S]*?)<\/style>/.exec(svelte)?.[1] ?? ''
const tokens = parse(read(resolve(stylesDir, 'tokens.css')))
const root = tokens.rules.find((r) => r.selector === ':root')?.decls ?? new Map<string, string>()
const scene = parse(style(read(resolve(srcDir, 'app', 'Scene.svelte'))))
const transitions = parse(read(resolve(stylesDir, 'transitions.css')))
const pagePanel = parse(style(read(resolve(srcDir, 'app', 'PagePanel.svelte'))))

/** The amount of a filter function in a filter list (`brightness(0.55) saturate(0.8)`), 1 when absent. */
function amount(filter: string, fn: string): number {
  const m = new RegExp(`${fn}\\(([\\d.]+)(%?)\\)`).exec(filter)
  if (!m) return 1
  return Number(m[1]) / (m[2] ? 100 : 1)
}

/** The rule of transitions.css for a pseudo-element, e.g. `::view-transition-old(scene)`. */
const pseudo = (name: string) => transitions.rules.filter((r) => r.selector.split(',').some((s) => s.trim() === name))
const decl = (name: string, prop: string) =>
  pseudo(name)
    .map((r) => r.decls.get(prop))
    .filter((v): v is string => v !== undefined)
    .at(-1)

describe('the resting dim', () => {
  test('one token dims the scene behind all four pages: the PLAY video and the three stills', () => {
    expect(root.get('--scene-dim')).toBeDefined()
    const filters = scene.rules.filter((r) => r.decls.has('filter')).map((r) => [r.selector, r.decls.get('filter')])
    expect(filters).toEqual([
      ['.bgv, .still', 'var(--scene-dim)'],
      ['.bgv.dim', 'var(--video-dim)'],
    ])
  })

  test('the resting dim does dim: the scene is darker than the picture itself', () => {
    expect(amount(root.get('--scene-dim') ?? '', 'brightness')).toBeLessThan(1)
  })

  test('the page-only dim token is gone: no page has a look of its own', () => {
    expect(root.has('--still-dim')).toBe(false)
  })

  test('the game running never brightens the video: its dim is at least as dark as the resting one', () => {
    const rest = root.get('--scene-dim') ?? ''
    const playing = root.get('--video-dim') ?? ''
    expect(amount(playing, 'brightness')).toBeLessThanOrEqual(amount(rest, 'brightness'))
    expect(amount(playing, 'saturate')).toBeLessThanOrEqual(amount(rest, 'saturate'))
  })
})

describe('a page change', () => {
  test('names the page panel while it runs, with the name whose fade and slide transitions.css plays', () => {
    // A rule gated by :active-view-transition applies only during a transition; at rest the panel has no name (a named
    // element is a backdrop root and would keep the cards from blurring the scene).
    const page = document.createElement('div')
    page.className = 'page'
    document.body.append(page)
    try {
      const during = pagePanel.rules
        .filter((r) => r.selector.includes(':active-view-transition'))
        .filter((r) =>
          page.matches(r.selector.replace(/:global\((.*?)\)/g, '$1').replace(':active-view-transition', '')),
        )
        .map((r) => r.decls.get('view-transition-name'))
      expect(during).toEqual(['page'])
      const atRest = pagePanel.rules.filter(
        (r) => !r.selector.includes(':active-view-transition') && r.decls.has('view-transition-name'),
      )
      expect(atRest).toEqual([])
    } finally {
      page.remove()
    }
    expect(animationName('::view-transition-old(page)')).not.toBe('')
    expect(animationName('::view-transition-new(page)')).not.toBe('')
  })

  const animationName = (name: string) => (decl(name, 'animation') ?? '').split(' ')[0] ?? ''

  test('keeps the old scene opaque under the new one, so the window never shows through', () => {
    const frames = transitions.keyframes.get(animationName('::view-transition-old(scene)'))
    expect(frames).toBeDefined()
    for (const frame of frames ?? []) expect(frame.get('opacity') ?? '1').toBe('1')
    // The old image keeps its last frame until the transition ends: the new one fades in over it.
    expect(decl('::view-transition-old(scene)', 'animation')).toMatch(/\b(both|forwards)\b/)
  })

  test('never brightens the scene: no frame of the pair lifts its brightness', () => {
    for (const name of ['::view-transition-old(scene)', '::view-transition-new(scene)']) {
      for (const frame of transitions.keyframes.get(animationName(name)) ?? [])
        expect(amount(frame.get('filter') ?? '', 'brightness'), name).toBeLessThanOrEqual(1)
    }
  })

  test('cross-fades the shade: the old one fades out as the new one fades in, adding up to one shade', () => {
    const out = decl('::view-transition-old(shade)', 'animation') ?? ''
    const into = decl('::view-transition-new(shade)', 'animation') ?? ''
    const [outName, ...outTiming] = out.split(' ')
    const [inName, ...inTiming] = into.split(' ')
    // Same duration, curve and delay: the two opacities add up to 1 at every moment.
    expect(outTiming.join(' ')).toBe(inTiming.join(' '))
    expect(outTiming.join(' ')).toMatch(/\bboth\b/)
    expect(transitions.keyframes.get(outName ?? '')).toEqual([new Map([['opacity', '0']])])
    expect(transitions.keyframes.get(inName ?? '')).toEqual([new Map([['opacity', '0']])])
    expect(/^to\b/.test(keyframeSelectors(outName ?? '')[0] ?? '')).toBe(true)
    expect(/^from\b/.test(keyframeSelectors(inName ?? '')[0] ?? '')).toBe(true)
    // plus-lighter adds the two images, so two half-faded shades make exactly one.
    for (const name of ['::view-transition-old(shade)', '::view-transition-new(shade)'])
      expect(decl(name, 'mix-blend-mode'), name).toBe('plus-lighter')
  })
})

/** The frame selectors (`from`, `to`, `50%`) of a keyframes block of transitions.css. */
function keyframeSelectors(name: string): string[] {
  const css = read(resolve(stylesDir, 'transitions.css'))
  const at = new RegExp(`@keyframes\\s+${name}\\s*\\{`).exec(css)
  if (!at) return []
  const body = blockBody(css, at.index + at[0].length - 1)
  return [...body.matchAll(/([^{}]+)\{/g)].map((m) => (m[1] ?? '').trim())
}
