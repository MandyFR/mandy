import type { SavesAnswer } from '../backend/types'
import { t, type MessageId } from '../i18n/index.svelte'

// Written out in full so that `pnpm i18n` sees every id.
const SENTENCE: Record<SavesAnswer['code'], MessageId> = {
  imported: 'setup.saves.imported',
  putBack: 'setup.saves.put_back',
  usable: 'setup.saves.used',
  gameRuns: 'setup.saves.locked',
  noSaves: 'setup.saves.refused.no_saves',
  noStory: 'setup.saves.refused.no_story',
  own: 'setup.saves.refused.own',
  held: 'setup.saves.refused.held',
  notCopied: 'setup.saves.refused.not_copied',
  setAside: 'setup.saves.refused.set_aside',
  inUse: 'setup.saves.refused.in_use',
  readOnly: 'setup.saves.refused.read_only',
  noDataFolder: 'setup.saves.refused.no_data_folder',
}

/** What the backend answered about the saves (pcsetup.rs `SavesAnswer`), in the player's language. */
export function savesSentence({ code, folder, listed, detail }: SavesAnswer): string {
  const said = t(SENTENCE[code], { folder: folder ?? '', detail: detail ?? '' })
  if (code === 'putBack' && folder) return `${said} ${t('setup.saves.put_back_kept', { folder })}`
  // Where the player's own saves went is what they look for next.
  return code === 'imported' && folder
    ? `${said} ${t(listed ? 'setup.saves.kept' : 'setup.saves.kept_other', { folder })}`
    : said
}
