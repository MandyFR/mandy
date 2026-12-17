import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import { LAUNCH_FIELDS, PATH_FIELDS } from './fields'

const config = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'config.rs'), 'utf8')
function accepted(field: string): string[] {
  const block = new RegExp(`matches!\\(\\s*options\\.${field}\\.as_str\\(\\),([\\s\\S]*?)\\)\\s*,`).exec(config)
  expect(block, field).not.toBeNull()
  return [...block![1]!.matchAll(/"([^"]+)"/g)].map((m) => m[1]!)
}
const field = (key: string) => LAUNCH_FIELDS.find((f) => f.key === key)!

describe('PATH_FIELDS (legacy pathFields)', () => {
  test('are the five paths, in the legacy order; no bindings file (the game keeps its keys itself)', () => {
    expect(PATH_FIELDS.map((f) => f.key)).toEqual(['gameDir', 'leonidaExe', 'dataDir', 'cacheDir', 'shaderReplace'])
  })
  test('keep the legacy flags', () => {
    const byKey = Object.fromEntries(PATH_FIELDS.map((f) => [f.key, f]))
    expect(byKey.leonidaExe!.ext).toBe('exe')
    expect(byKey.shaderReplace).toMatchObject({ optional: true, advanced: true })
    expect(byKey.gameDir!.optional).toBeUndefined()
  })
})

describe('LAUNCH_FIELDS (legacy launchFields)', () => {
  test('keep the legacy controls', () => {
    expect(field('console').control).toBe('segmented')
    expect(field('useMfgUnlocker').control).toBe('toggle')
    expect(field('subrenderWorkers').control).toBe('select')
    expect(field('textureSharpness').control).toBe('segmented')
    expect(field('streamBudget')).toMatchObject({ control: 'integer', min: 1, unit: 'MB' })
    expect(field('cardBudget')).toMatchObject({ control: 'integer', min: 1, unit: 'MB' })
    expect(field('dstorageCacheGb')).toMatchObject({ control: 'integer', min: 0, unit: 'GB' })
    expect(field('mfgUnlocker').control).toBe('dll')
    expect(field('advanced').control).toBe('text')
  })
  test('choices are the ones the backend validates (config.rs)', () => {
    expect(field('console').choices).toEqual(['series-s', 'series-x'])
    expect(accepted('console').sort()).toEqual([...field('console').choices!].sort())
    expect(accepted('dlss_preset').sort()).toEqual([...field('dlssPreset').choices!].sort())
    expect(accepted('texture_sharpness').sort()).toEqual([...field('textureSharpness').choices!].sort())
    expect(field('displayMode')).toMatchObject({ control: 'segmented', choices: ['default', 'borderless', 'windowed'] })
    expect(field('hdr')).toMatchObject({ control: 'segmented', choices: ['default', 'on', 'off'] })
    expect(accepted('display_mode').sort()).toEqual([...field('displayMode').choices!].sort())
    expect(accepted('hdr').sort()).toEqual([...field('hdr').choices!].sort())
    const workers = /const WORKERS: [^=]*= (\d+)\.\.=(\d+);/.exec(config)!
    const [from, to] = [Number(workers[1]), Number(workers[2])]
    expect(field('subrenderWorkers').choices).toEqual(Array.from({ length: to - from + 1 }, (_, i) => String(from + i)))
  })
  test('placeholders', () => {
    expect(field('dstorageCacheGb').placeholder).toBe('256')
  })
})
