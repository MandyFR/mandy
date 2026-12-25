import { fireEvent, render, screen } from '@testing-library/svelte'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { compile } from 'svelte/compiler'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../lib/i18n/index.svelte'
import { testBackend } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import App from './App.svelte'
import { PAGES, tabId, type Page } from './routes'

/*
 * A `backdrop-filter` blurs only what is painted inside its backdrop root: the nearest ancestor that has opacity below
 * 1, a filter, a mask or clip-path, a backdrop-filter, a blend mode, a `will-change` naming one of these, or a
 * `view-transition-name` (Filter Effects 2, "Backdrop Root"; CSS View Transitions 1, 2.1.1: a named element forms one
 * at any time, not only while a transition runs). A dark card inside such an ancestor shows the scene behind the
 * window sharp through its translucent fill instead of blurred. This guard reads the rules of every component and
 * stylesheet, renders each page, and checks that no ancestor of a blurred element matches a rule that makes it a
 * backdrop root at rest. Rules gated by `:active-view-transition` only match while a transition runs, so they pass.
 */

const srcDir = resolve(dirname(fileURLToPath(import.meta.url)), '..')

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? walk(path) : [path]
  })
}

/** Body of the block whose `{` is at `open` (exclusive of the braces). */
function blockBody(text: string, open: number): string {
  let depth = 0
  for (let i = open; i < text.length; i++) {
    if (text[i] === '{') depth++
    else if (text[i] === '}' && --depth === 0) return text.slice(open + 1, i)
  }
  throw new Error('unbalanced braces')
}

interface Rule {
  file: string
  selector: string
  decls: [string, string][]
}

interface Sheet {
  rules: Rule[]
  /** Keyframes name -> the properties its frames set. */
  keyframes: Map<string, Set<string>>
}

function declarations(body: string): [string, string][] {
  return body
    .split(';')
    .map((d) => d.trim())
    .filter((d) => d.includes(':'))
    .map((d) => {
      const at = d.indexOf(':')
      return [d.slice(0, at).trim().toLowerCase(), d.slice(at + 1).trim()] as [string, string]
    })
}

/** The style rules (inside @media and @supports too) and keyframes of one stylesheet. */
function parseCss(css: string, file = 'inline'): Sheet {
  const sheet: Sheet = { rules: [], keyframes: new Map() }
  const source = css.replace(/\/\*[\s\S]*?\*\//g, '')
  const visit = (text: string): void => {
    let at = 0
    while (at < text.length) {
      const open = text.indexOf('{', at)
      if (open < 0) return
      const prelude = text.slice(at, open).trim()
      const body = blockBody(text, open)
      at = open + body.length + 2
      const frames = /^@keyframes\s+(?:-global-)?([\w-]+)/.exec(prelude)
      if (frames) {
        const props = new Set<string>()
        for (const frame of body.matchAll(/\{([^{}]*)\}/g))
          for (const [name] of declarations(frame[1] ?? '')) props.add(name)
        sheet.keyframes.set(frames[1] ?? '', props)
      } else if (prelude.startsWith('@')) visit(body)
      else sheet.rules.push({ file, selector: prelude, decls: declarations(body) })
    }
  }
  visit(source)
  return sheet
}

/** `:global(x)` is Svelte's way to leave `x` unscoped; in the rendered DOM it is plain `x`. */
const unwrapGlobal = (selector: string): string => {
  let out = selector
  for (;;) {
    const at = out.indexOf(':global(')
    if (at < 0) return out
    let depth = 0
    let end = at + ':global'.length
    for (; end < out.length; end++) {
      if (out[end] === '(') depth++
      else if (out[end] === ')' && --depth === 0) break
    }
    out = out.slice(0, at) + out.slice(at + ':global('.length, end) + out.slice(end + 1)
  }
}

/** The selectors of a list, split at its top-level commas. */
function selectorList(selector: string): string[] {
  const parts: string[] = []
  let depth = 0
  let start = 0
  for (let i = 0; i < selector.length; i++) {
    if (selector[i] === '(') depth++
    else if (selector[i] === ')') depth--
    else if (selector[i] === ',' && depth === 0) {
      parts.push(selector.slice(start, i))
      start = i + 1
    }
  }
  parts.push(selector.slice(start))
  return parts.map((p) => unwrapGlobal(p.trim())).filter(Boolean)
}

/**
 * Whether a rule's selector matches the element while no transition runs. Pseudo-elements style no element of the
 * DOM; `:active-view-transition` matches only during a transition. A selector the DOM cannot evaluate is reported.
 */
function matchesAtRest(el: Element, selector: string, unreadable: Set<string>): boolean {
  return selectorList(selector).some((part) => {
    if (part.includes('::') || part.includes(':active-view-transition')) return false
    try {
      return el.matches(part)
    } catch {
      unreadable.add(part)
      return false
    }
  })
}

const ROOT_PROPS = [
  'opacity',
  'filter',
  'backdrop-filter',
  'mask',
  'mask-image',
  'mask-border',
  '-webkit-mask',
  '-webkit-mask-image',
  'clip-path',
  'mix-blend-mode',
  'view-transition-name',
]

/** Why a declaration makes its element a backdrop root, or null. */
function rootReason(name: string, value: string, keyframes: Map<string, Set<string>>): string | null {
  const v = value.replace(/\s*!important$/, '').trim()
  if (name === 'opacity') return /^(1|1\.0*|100%)$/.test(v) ? null : `opacity: ${v}`
  if (name === 'mix-blend-mode') return v === 'normal' ? null : `${name}: ${v}`
  if (ROOT_PROPS.includes(name)) return v === 'none' ? null : `${name}: ${v}`
  if (name === 'will-change') {
    const listed = v.split(',').map((p) => p.trim())
    return listed.some((p) => ROOT_PROPS.includes(p)) ? `will-change: ${v}` : null
  }
  if (name === 'animation' || name === 'animation-name') {
    for (const token of v.split(/[\s,]+/)) {
      const props = keyframes.get(token)
      if (props && [...props].some((p) => ROOT_PROPS.includes(p))) return `animation ${token}`
    }
  }
  return null
}

/** Whether a rule gives its element a backdrop-filter. */
const blurs = (rule: Rule): boolean => rule.decls.some(([n, v]) => n === 'backdrop-filter' && v.trim() !== 'none')

function describeEl(el: Element): string {
  const classes = [...el.classList].filter((c) => !/^(svelte|s)-/.test(c))
  return el.tagName.toLowerCase() + classes.map((c) => `.${c}`).join('')
}

/**
 * Every blurred element in `root`'s document with an ancestor that is a backdrop root at rest, as
 * "blurred <- ancestor: rule (file): reason".
 */
function trappedBlurs(root: Element, sheet: Sheet, unreadable = new Set<string>()): string[] {
  const doc = root.ownerDocument
  const found: string[] = []
  const blurRules = sheet.rules.filter(blurs)
  const blurred = [...root.querySelectorAll('*')].filter((el) =>
    blurRules.some((r) => matchesAtRest(el, r.selector, unreadable)),
  )
  for (const el of blurred) {
    for (let up = el.parentElement; up && up !== doc.documentElement; up = up.parentElement) {
      for (const rule of sheet.rules) {
        if (!matchesAtRest(up, rule.selector, unreadable)) continue
        for (const [name, value] of rule.decls) {
          const why = rootReason(name, value, sheet.keyframes)
          if (why) found.push(`${describeEl(el)} <- ${describeEl(up)}: ${rule.selector} (${rule.file}): ${why}`)
        }
      }
      for (const [name, value] of declarations(up.getAttribute('style') ?? '')) {
        const why = rootReason(name, value, sheet.keyframes)
        if (why) found.push(`${describeEl(el)} <- ${describeEl(up)}: inline style: ${why}`)
      }
    }
  }
  return [...new Set(found)]
}

/**
 * The rules and keyframes of every stylesheet and component under src. A component's style is compiled as the app
 * compiles it, so its selectors carry the component's scoping class and match only the elements of that component.
 */
function appSheet(): Sheet {
  const sheet: Sheet = { rules: [], keyframes: new Map() }
  for (const file of walk(srcDir)) {
    const name = relative(srcDir, file).split(sep).join('/')
    let css: string
    if (file.endsWith('.css')) css = readFileSync(file, 'utf8')
    else if (file.endsWith('.svelte')) {
      css = compile(readFileSync(file, 'utf8'), { filename: file, css: 'external', generate: 'client' }).css?.code ?? ''
    } else continue
    const part = parseCss(css, name)
    sheet.rules.push(...part.rules)
    for (const [k, v] of part.keyframes) sheet.keyframes.set(k, new Set([...(sheet.keyframes.get(k) ?? []), ...v]))
  }
  return sheet
}

describe('the guard', () => {
  const css = `
    .wrap { opacity: 0.5; }
    .named { view-transition-name: page; }
    :global(:root:active-view-transition) .gated { view-transition-name: page; }
    .anim { animation: fade-in 300ms backwards; }
    @keyframes fade-in { from { opacity: 0; } }
    .card { backdrop-filter: blur(12px); }
  `
  const mount = (html: string): HTMLElement => {
    const host = document.createElement('div')
    host.setAttribute('id', 'guard-host')
    host.append(document.createRange().createContextualFragment(html))
    document.body.append(host)
    return host
  }
  afterEach(() => document.getElementById('guard-host')?.remove())

  test('sees a card under a translucent, a named or an animated ancestor', () => {
    const host = mount(
      '<div class="wrap"><i class="card"></i></div><div class="named"><i class="card"></i></div>' +
        '<div class="anim"><i class="card"></i></div><div style="clip-path: inset(0)"><i class="card"></i></div>',
    )
    const found = trappedBlurs(host, parseCss(css))
    expect(found).toHaveLength(4)
    expect(found.join('\n')).toMatch(/div\.wrap: \.wrap .*opacity: 0\.5/)
    expect(found.join('\n')).toMatch(/div\.named: \.named .*view-transition-name: page/)
    expect(found.join('\n')).toMatch(/div\.anim: .*animation fade-in/)
    expect(found.join('\n')).toMatch(/inline style: clip-path/)
  })

  test('passes a card whose ancestors are plain, or named only while a transition runs', () => {
    const host = mount('<div class="gated"><i class="card"></i></div><div><i class="card"></i></div>')
    expect(trappedBlurs(host, parseCss(css))).toEqual([])
  })
})

function env(reduced: boolean): MotionEnv {
  return {
    now: () => Date.now(),
    setTimer: () => () => {},
    listen: () => () => {},
    visible: () => true,
    focused: () => Promise.resolve(true),
    onFocusChanged: () => Promise.resolve(() => {}),
    reducedMotion: () => ({ matches: reduced, onChange: () => () => {} }),
    minimized: () => Promise.resolve(false),
    onResized: () => Promise.resolve(() => {}),
  }
}

describe('every page', () => {
  beforeEach(() => {
    i18n.setLang('en')
    localStorage.clear()
    // PC SETUP was opened once on this PC already: the app starts on PLAY.
    localStorage.setItem('mandy.setupSeen', '1')
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockImplementation(() => Promise.resolve())
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
  })
  afterEach(() => vi.restoreAllMocks())

  const cases: { scenario: 'ready' | 'first-run' | 'settings-loaded'; reduced: boolean }[] = [
    { scenario: 'ready', reduced: true },
    { scenario: 'settings-loaded', reduced: false },
    { scenario: 'first-run', reduced: false },
  ]

  test.each(cases)(
    'blurs the scene behind its dark cards: no backdrop root above them ($scenario, reduced motion $reduced)',
    async ({ scenario, reduced }) => {
      const sheet = appSheet()
      const t = testBackend({ scenario })
      render(App, { backend: t.backend, motionEnv: env(reduced) })
      await screen.findByRole('tablist')
      const frame = screen.getByTestId('app-frame')
      // Motion on: the intro plays; a press skips it, as in the app.
      await fireEvent.pointerDown(frame)

      const unreadable = new Set<string>()
      const seen: Record<string, number> = {}
      const trapped: string[] = []
      const order: Page[] = [...PAGES.filter((p) => p !== 'play'), 'play']
      for (const page of order) {
        const tab = document.getElementById(tabId(page))
        if (!tab) throw new Error(`no tab for ${page}`)
        await fireEvent.click(tab)
        await new Promise((r) => setTimeout(r, 0))
        const blurRules = sheet.rules.filter(blurs)
        seen[page] = [...frame.querySelectorAll('*')].filter((el) =>
          blurRules.some((r) => matchesAtRest(el, r.selector, unreadable)),
        ).length
        trapped.push(...trappedBlurs(frame, sheet, unreadable).map((line) => `${page}: ${line}`))
      }

      expect([...unreadable], 'selectors the guard could not evaluate').toEqual([])
      // The guard looked at something on every page: each one has at least one dark card.
      for (const page of PAGES) expect(seen[page], `blurred elements on ${page}`).toBeGreaterThan(0)
      expect(trapped).toEqual([])
    },
    // Every rule of the app against every element of six pages: slow beside the other files.
    20_000,
  )
})
