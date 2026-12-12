import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'

const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Fold.svelte'), 'utf8')
const css = (/<style[^>]*>([\s\S]*?)<\/style>/.exec(source)?.[1] ?? '').replace(/\/\*[\s\S]*?\*\//g, '')

/** Declarations of the rules whose selector matches `selector`, outside any @media block. */
function rulesFor(text: string, selector: RegExp): string[] {
  return [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter((m) => selector.test((m[1] ?? '').trim()))
    .map((m) => m[2] ?? '')
}

// The chevron and the rows move with a transition and an animation, not a `.loop`: base.css does not reach them.
test('with motion off, the chevron does not turn and the rows do not slide in', () => {
  const off = rulesFor(css, /data-motion=['"]off['"]/).join(';')
  expect(off).toMatch(/transition:\s*none/)
  expect(off).toMatch(/animation:\s*none/)
})

test('with reduced motion, the chevron does not turn and the rows do not slide in', () => {
  const media = /@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{([\s\S]*?\})\s*\}/.exec(css)?.[1] ?? ''
  expect(media).toMatch(/transition:\s*none/)
  expect(media).toMatch(/animation:\s*none/)
})
