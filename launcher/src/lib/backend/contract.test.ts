import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import { COMMAND_NAMES } from './commands'
import { EVENT_NAMES } from './events'

const rustDir = join(process.cwd(), 'src-tauri', 'src')
const rustFiles = readdirSync(rustDir).filter((f) => f.endsWith('.rs'))

describe('the Rust side matches the front end', () => {
  test('generate_handler! lists exactly the command names', () => {
    const main = readFileSync(join(rustDir, 'main.rs'), 'utf8')
    const block = /generate_handler!\[([\s\S]*?)\]/.exec(main)
    expect(block).not.toBeNull()
    const names = block![1]!
      .replace(/\/\/.*$/gm, '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean)
    expect(new Set(names)).toEqual(new Set(COMMAND_NAMES))
    expect(names).toHaveLength(COMMAND_NAMES.length)
  })

  test('the event names quoted in the Rust sources are exactly EVENT_NAMES', () => {
    const found = new Set<string>()
    for (const file of rustFiles) {
      const text = readFileSync(join(rustDir, file), 'utf8')
      for (const m of text.matchAll(/"([a-z]+-(?:status|log|progress|stats|changed))"/g)) found.add(m[1]!)
    }
    expect(found).toEqual(new Set(EVENT_NAMES))
  })

  test('PreparedFor has every field stats.rs serialises, camelCased, none optional (each is a plain String)', () => {
    const rust = readFileSync(join(rustDir, 'stats.rs'), 'utf8')
    const struct = /#\[serde\(rename_all = "camelCase"\)\]\s*pub struct PreparedFor \{([\s\S]*?)\n\}/.exec(rust)
    expect(struct).not.toBeNull()
    const fields = [...struct![1]!.matchAll(/^\s*pub (\w+): String,/gm)].map((m) =>
      m[1]!.replace(/_(\w)/g, (_all, c: string) => c.toUpperCase()),
    )
    const types = readFileSync(join(process.cwd(), 'src', 'lib', 'backend', 'types.ts'), 'utf8')
    const shape = /export interface PreparedFor \{([\s\S]*?)\n\}/.exec(types)
    expect(shape).not.toBeNull()
    const props = [...shape![1]!.matchAll(/^\s*(\w+)(\??): string$/gm)].map((m) => `${m[1]}${m[2]}`)
    expect(fields).toContain('cacheDir')
    expect(props).toEqual(fields)
  })

  test('prepare_status is registered (Task 7)', () => {
    const main = readFileSync(join(rustDir, 'main.rs'), 'utf8')
    expect(main).toMatch(/generate_handler!\[[\s\S]*\bprepare_status\b[\s\S]*\]/)
  })
})
