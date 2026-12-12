import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'

const srcDir = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..')

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? walk(path) : [path]
  })
}

/** The rules of a component's <style> that start a `loop-*` animation, as [selector, body]. */
function loopAnimationRules(source: string): [string, string][] {
  const style = /<style[^>]*>([\s\S]*?)<\/style>/.exec(source)?.[1] ?? ''
  const css = style.replace(/\/\*[\s\S]*?\*\//g, '')
  const rules: [string, string][] = []
  for (const match of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const body = match[2] ?? ''
    if (/\banimation(-name)?\s*:[^;]*\bloop-[\w-]+/.test(body)) rules.push([(match[1] ?? '').trim(), body])
  }
  return rules
}

// A scoped selector gets the component's class (specificity 0,1,0 more); base.css switches loops off with a rule on
// `.loop` alone (0,1,0), which a plain `.x.loop { animation }` beats. Inside `:where()` the scoping adds nothing.
test('a scoped rule that starts a loop-* animation is wrapped in :where(), so base.css can pause or remove it', () => {
  const files = walk(srcDir).filter((p) => p.endsWith('.svelte'))
  let found = 0
  for (const file of files) {
    for (const [selector] of loopAnimationRules(readFileSync(file, 'utf8'))) {
      found++
      expect(selector, `${relative(srcDir, file).split(sep).join('/')}: ${selector}`).toContain(':where(')
    }
  }
  expect(found).toBeGreaterThan(0)
})

test('the guard sees an unwrapped rule', () => {
  const bad = '<div></div><style>.cap { animation: loop-blink 1s infinite; }</style>'
  expect(loopAnimationRules(bad)).toEqual([['.cap', ' animation: loop-blink 1s infinite; ']])
})
