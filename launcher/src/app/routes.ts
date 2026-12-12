import type { MessageId } from '../lib/i18n/index.svelte'

/** The four pages, in the order of the top bar. */
export const PAGES = ['play', 'setup', 'settings', 'console'] as const
export type Page = (typeof PAGES)[number]

// Written out in full so that `pnpm i18n` sees every id.
export const PAGE_LABEL: Record<Page, MessageId> = {
  play: 'nav.play',
  setup: 'nav.setup',
  settings: 'nav.settings',
  console: 'nav.console',
}

/** The ids that tie a tab to its panel. */
export const tabId = (page: Page): string => `tab-${page}`
export const panelId = (page: Page): string => `panel-${page}`
