import { expect, test } from 'vitest'
import en from '../lib/i18n/locales/en.json'
import { PAGES, PAGE_LABEL } from './routes'

test('the four pages in the order of the top bar', () => {
  expect([...PAGES]).toEqual(['play', 'setup', 'settings', 'console'])
})

test('every page has a label id that exists in English', () => {
  for (const page of PAGES) expect(en).toHaveProperty(PAGE_LABEL[page])
})
