// @vitest-environment node
import { expect, test } from 'vitest'
import config from '../vite.config'

test('the dev server does not watch the Rust side (a cargo build writing target/ made the watcher crash with EBUSY)', () => {
  const ignored = config.server?.watch?.ignored
  expect(Array.isArray(ignored) ? ignored : [ignored]).toContain('**/src-tauri/**')
})
