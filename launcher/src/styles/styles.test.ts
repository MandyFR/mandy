import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, test } from 'vitest'

const stylesDir = dirname(fileURLToPath(import.meta.url))
const srcDir = resolve(stylesDir, '..')
const launcherDir = resolve(srcDir, '..')
const fontsDir = resolve(srcDir, 'assets', 'fonts')

const read = (path: string) => readFileSync(path, 'utf8')
const stripComments = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, '')

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? walk(path) : [path]
  })
}

const isTest = (path: string) => /\.test\.ts$/.test(path)
const sourceFiles = () => walk(srcDir).filter((path) => /\.(css|svelte|ts)$/.test(path) && !isTest(path))

/** Body of the block whose `{` is at `open` (exclusive of the braces). */
function blockBody(text: string, open: number): string {
  let depth = 0
  for (let i = open; i < text.length; i++) {
    if (text[i] === '{') depth++
    else if (text[i] === '}' && --depth === 0) return text.slice(open + 1, i)
  }
  throw new Error('unbalanced braces')
}

/** Custom property names declared in the rules of tokens.css whose selector names `[data-theme='<id>']`. */
function themeBlocks(css: string): Map<string, Set<string>> {
  const blocks = new Map<string, Set<string>>()
  const source = stripComments(css)
  for (const match of source.matchAll(/([^{}]+)\{/g)) {
    const selector = match[1] ?? ''
    const id = /\[data-theme='([\w-]+)'\]/.exec(selector)?.[1]
    if (id === undefined) continue
    const body = blockBody(source, match.index + match[0].length - 1)
    const names = new Set([...body.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1] ?? ''))
    blocks.set(id, new Set([...(blocks.get(id) ?? []), ...names]))
  }
  return blocks
}

/** Every `@keyframes loop-*` of a CSS or Svelte file as name -> declared property names. */
function loopKeyframes(text: string): Map<string, string[]> {
  const found = new Map<string, string[]>()
  const source = stripComments(text)
  for (const match of source.matchAll(/@keyframes\s+(?:-global-)?(loop-[\w-]+)\s*\{/g)) {
    const body = blockBody(source, match.index + match[0].length - 1)
    const props: string[] = []
    for (const frame of body.matchAll(/\{([^{}]*)\}/g)) {
      for (const decl of (frame[1] ?? '').split(';')) {
        const name = decl.split(':')[0]?.trim()
        if (name) props.push(name)
      }
    }
    found.set(match[1] ?? '', props)
  }
  return found
}

describe('design foundation', () => {
  test('the four themes define the same custom properties', () => {
    const blocks = themeBlocks(read(join(stylesDir, 'tokens.css')))
    expect([...blocks.keys()].sort()).toEqual(['ember', 'mono', 'ocean', 'sunset'])
    const sunset = blocks.get('sunset')
    expect(sunset?.size).toBeGreaterThan(0)
    for (const [id, names] of blocks) {
      expect([id, [...names].sort()]).toEqual([id, [...(sunset ?? [])].sort()])
    }
  })

  test('no token of the Keybinds page is left (keys are set in the game’s own menu)', () => {
    const tokens = read(join(stylesDir, 'tokens.css'))
    expect(tokens).not.toMatch(/--(?:row-keybind|keycap|add-key|r-keycap|shadow-keycap)\b/)
  })

  test('nothing loads from the network', () => {
    const files = [...sourceFiles(), join(launcherDir, 'index.html')]
    expect(files.length).toBeGreaterThan(3)
    const offenders = files
      .filter((path) => {
        const source = read(path)
        const name = relative(launcherDir, path).split(sep).join('/')
        if (name === 'src/pages/benchmark/BenchmarkPage.svelte') {
          // The credit opens in the system browser through open_link.
          return /https?:\/\//.test(source.replace('href="https://github.com/VIrage-bench/VIrage"', ''))
        }
        if (name === 'src/pages/benchmark/report.ts') {
          // The report draws the repository URL as text in the PNG.
          return /https?:\/\//.test(source.replace("text('https://github.com/VIrage-bench/VIrage'", 'text('))
        }
        return /https?:\/\//.test(source)
      })
      .map((path) => relative(launcherDir, path).split(sep).join('/'))
    expect(offenders).toEqual([])
  })

  test('fonts.css names only bundled files', () => {
    const css = stripComments(read(join(stylesDir, 'fonts.css')))
    const urls = [...css.matchAll(/url\(\s*(['"]?)([^'")]+)\1\s*\)/g)].map((m) => m[2] ?? '')
    expect(urls.length).toBeGreaterThan(0)
    for (const url of urls) {
      const file = resolve(stylesDir, url)
      expect(file.startsWith(fontsDir + sep), `${url} is outside src/assets/fonts`).toBe(true)
      expect(existsSync(file), `${url} does not exist`).toBe(true)
    }
  })

  test('no text can be selected but what the player writes', () => {
    const base = stripComments(read(join(stylesDir, 'base.css')))
    const rule = (selector: RegExp) => blockBody(base, base.indexOf('{', base.search(selector)))
    for (const property of ['-webkit-user-select', 'user-select']) {
      expect(rule(/html,\s*body \{/)).toMatch(new RegExp(`(^|\\s)${property}: none`))
      expect(rule(/input,\s*textarea \{/)).toMatch(new RegExp(`(^|\\s)${property}: text`))
    }
    const others = sourceFiles().filter((path) => /user-select: (text|auto|all)/.test(read(path)))
    expect(others.map((path) => relative(srcDir, path))).toEqual([join('styles', 'base.css')])
  })

  test('a control pressed with the mouse gets no ring', () => {
    const base = stripComments(read(join(stylesDir, 'base.css')))
    expect(base).toMatch(
      /:root:not\(\[data-keys\]\) :focus-visible:not\(input, textarea\) \{\s*outline: none !important;/,
    )
  })

  test('continuous animations move only opacity and transform', () => {
    const all = new Map<string, string[]>()
    for (const path of sourceFiles().filter((p) => /\.(css|svelte)$/.test(p))) {
      for (const [name, props] of loopKeyframes(read(path))) all.set(name, props)
    }
    expect(all.size).toBeGreaterThan(0)
    for (const [name, props] of all) {
      expect(props.length, `${name} declares nothing`).toBeGreaterThan(0)
      for (const prop of props) expect(['opacity', 'transform'], `${name}: ${prop}`).toContain(prop)
    }
  })

  test('motion off pauses every loop', () => {
    const css = stripComments(read(join(stylesDir, 'base.css'))).replace(/\s+/g, ' ')
    const rule = ":root[data-motion='off'] .loop, :root[data-motion='off'] .loop * { animation-play-state: paused; }"
    expect(css).toContain(rule)
  })
})
