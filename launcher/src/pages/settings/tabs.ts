import type { MessageId } from '../../lib/i18n/index.svelte'
import type { SettingsTabId } from '../../lib/settings/layout'

/** The tabs in nav order, with their titles (written out in full so that `pnpm i18n` sees every id). */
export const SETTINGS_TABS: { id: SettingsTabId; label: MessageId }[] = [
  { id: 'image', label: 'settings.tab.image' },
  { id: 'display', label: 'settings.tab.display' },
  { id: 'paths', label: 'settings.tab.paths' },
  { id: 'launcher', label: 'settings.tab.launcher' },
  { id: 'advanced', label: 'settings.tab.advanced' },
]

export const TAB_LABEL: Record<SettingsTabId, MessageId> = Object.fromEntries(
  SETTINGS_TABS.map((tab) => [tab.id, tab.label]),
) as Record<SettingsTabId, MessageId>
