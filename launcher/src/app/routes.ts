import type { MessageId } from '../lib/i18n/index.svelte'
import { onLinux, onMac } from '../lib/util'

/** Pages in the order of the top bar. */
export const PAGES = ['play', 'benchmark', 'setup', 'settings', 'mods', 'console'] as const
export type Page = (typeof PAGES)[number]

/** The pages this PC has. The benchmark drives the game as Windows lets it (`benchmark.rs`): none on Linux or a Mac. */
export const pagesHere = (): readonly Page[] =>
  onLinux() || onMac() ? PAGES.filter((page) => page !== 'benchmark') : PAGES

// Written out in full so that `pnpm i18n` sees every id.
export const PAGE_LABEL: Record<Page, MessageId> = {
  play: 'nav.play',
  benchmark: 'nav.benchmark',
  setup: 'nav.setup',
  settings: 'nav.settings',
  mods: 'nav.mods',
  console: 'nav.console',
}

/** The ids that tie a tab to its panel. */
export const tabId = (page: Page): string => `tab-${page}`
export const panelId = (page: Page): string => `panel-${page}`
