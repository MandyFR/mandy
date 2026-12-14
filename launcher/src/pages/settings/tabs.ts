import type { MessageId } from '../../lib/i18n/index.svelte'
import type { SettingsTabId } from '../../lib/settings/layout'

/**
 * The tabs in nav order, with their titles (written out in full so that `pnpm i18n` sees every id). `short` is the
 * nav's own label when the title does not fit on one line beside the changed count; the title stays in its tooltip
 * and over the search results.
 */
export const SETTINGS_TABS: { id: SettingsTabId; label: MessageId; short?: MessageId }[] = [
  { id: 'graphics', label: 'settings.tab.graphics' },
  { id: 'upscaling', label: 'settings.tab.upscaling', short: 'settings.tab.short.upscaling' },
  { id: 'paths', label: 'settings.tab.paths' },
  { id: 'advanced', label: 'settings.tab.advanced' },
]

export const TAB_LABEL: Record<SettingsTabId, MessageId> = Object.fromEntries(
  SETTINGS_TABS.map((tab) => [tab.id, tab.label]),
) as Record<SettingsTabId, MessageId>
