import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'

const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Shell.svelte'), 'utf8')
const css = (/<style[^>]*>([\s\S]*?)<\/style>/.exec(source)?.[1] ?? '').replace(/\/\*[\s\S]*?\*\//g, '')
const frame = /\.win\s*\{([^{}]*)\}/.exec(css)?.[1] ?? ''

// `overflow: hidden` makes the frame a scroll container: a focus() on the drawer waiting off to its right (or a find in
// page) could scroll the whole interface sideways. `clip` cuts the same way and cannot be scrolled. The line before
// it is the fallback for a browser without `clip`; a browser with it ignores the fallback (the later declaration wins).
test('the frame clips its overflow instead of hiding it, with hidden first as the fallback', () => {
  const overflow = [...frame.matchAll(/overflow\s*:\s*([\w-]+)\s*;/g)].map((m) => m[1])
  expect(overflow).toEqual(['hidden', 'clip'])
})
