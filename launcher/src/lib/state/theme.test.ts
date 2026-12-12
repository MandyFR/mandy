import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import { THEME_IDS, THEME_PRESET, themeFromPreset } from './theme'

describe('themeFromPreset', () => {
  test.each([
    ['mandy', 'sunset'],
    ['ember', 'ember'],
    ['obsidian', 'ocean'],
    ['zinc', 'mono'],
    ['paper', 'sunset'],
    ['chalk', 'mono'],
    ['', 'sunset'],
    ['something-else', 'sunset'],
  ])('%s gives %s', (preset, id) => {
    expect(themeFromPreset(preset)).toBe(id)
  })

  test('every Sunrise theme comes back from the preset it is stored as', () => {
    for (const id of THEME_IDS) expect(themeFromPreset(THEME_PRESET[id])).toBe(id)
  })
})

describe('the stored preset', () => {
  test('is the one the table says', () => {
    expect(THEME_PRESET).toEqual({ sunset: 'mandy', ember: 'ember', ocean: 'obsidian', mono: 'zinc' })
  })

  test('is one the beta launcher accepts (src-tauri/src/config.rs)', () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'config.rs'), 'utf8')
    const block = /matches!\(\s*self\.theme\.preset\.as_str\(\),([\s\S]*?)\)/.exec(rust)
    expect(block).not.toBeNull()
    const accepted = [...block![1]!.matchAll(/"([a-z]+)"/g)].map((m) => m[1]!)
    expect(accepted.length).toBeGreaterThan(3)
    for (const id of THEME_IDS) expect(accepted).toContain(THEME_PRESET[id])
  })
})
