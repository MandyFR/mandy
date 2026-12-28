import { expect, test, vi } from 'vitest'
import en from '../lib/i18n/locales/en.json'
import { PAGES, PAGE_LABEL, pagesHere } from './routes'

test('the pages in the order of the top bar, the one of the versions before', () => {
  expect([...PAGES]).toEqual(['play', 'benchmark', 'setup', 'settings', 'mods', 'console'])
})

test('every page has a label id that exists in English', () => {
  for (const page of PAGES) expect(en).toHaveProperty(PAGE_LABEL[page])
})

test('the Benchmark page, which drives the game on Windows only, is not there on Linux', () => {
  expect(pagesHere()).toEqual(PAGES)
  const agent = vi.spyOn(navigator, 'userAgent', 'get')
  agent.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
  expect(pagesHere()).toEqual(['play', 'setup', 'settings', 'mods', 'console'])
  agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)')
  expect(pagesHere(), 'nor on a Mac').toEqual(['play', 'setup', 'settings', 'mods', 'console'])
  agent.mockRestore()
})
