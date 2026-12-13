import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { INTRO_MS, UI_IN_MS } from './intro'

const tokens = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '..', 'styles', 'tokens.css'), 'utf8')

function seconds(name: string): number {
  const value = new RegExp(`${name}:\\s*([\\d.]+)(ms|s);`).exec(tokens)
  if (!value) throw new Error(`${name} is not in tokens.css`)
  return Number(value[1]) * (value[2] === 's' ? 1000 : 1)
}

test('the intro timers are the tokens the CSS animations use', () => {
  expect(INTRO_MS).toBe(seconds('--dur-intro'))
  expect(UI_IN_MS).toBe(seconds('--dur-intro-ui-delay'))
})

test('the interface comes in before the intro ends', () => {
  expect(UI_IN_MS).toBeLessThan(INTRO_MS)
})
