import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'

// package.json's scripts: `pnpm check` (what developers and reviews run) fails on a svelte-check warning; the release
// build (`pnpm build`, Tauri's beforeBuildCommand) still type-checks first but fails on errors only, so a warning a newer
// svelte-check adds cannot stop a release.
const scripts = (
  JSON.parse(readFileSync(join(process.cwd(), 'package.json'), 'utf8')) as { scripts: Record<string, string> }
).scripts

describe('the check and build scripts', () => {
  test('pnpm check fails on a warning', () => {
    expect(scripts.check).toMatch(/^svelte-check .*--fail-on-warnings/)
  })

  test('pnpm build type-checks first and fails on errors only, then builds', () => {
    const build = scripts.build ?? ''
    expect(build).toMatch(/^svelte-check --tsconfig \.\/tsconfig\.json && vite build$/)
    expect(build).not.toContain('--fail-on-warnings')
    expect(build).not.toContain('pnpm check')
  })
})
