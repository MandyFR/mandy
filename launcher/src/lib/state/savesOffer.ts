import type { Commands } from '../backend/commands'
import type { Config } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notice } from './notices.svelte'

export interface SavesOfferDeps {
  commands: Pick<Commands, 'currentSave'>
  saves: { find(): Promise<void>; readonly sources: readonly unknown[]; requestReveal(): void }
  settings: { readonly config: Config; markSavesOffered(): void }
  notices: { push(notice: Omit<Notice, 'id'>): string; dismiss(id: string): void }
  /** Opens PC SETUP (its import card is near the top). */
  open: () => void
}

/**
 * The start's offer to import saves: when Mandy holds no story save of its own and the search finds some on this PC, a
 * notice asks whether to import them, with a button to PC SETUP's import card. Closed or used, it is saved in
 * config.json (`savesOffered`) and not shown again. Returns whether the notice was shown; a failure shows nothing.
 */
export async function offerSaves(deps: SavesOfferDeps): Promise<boolean> {
  const { config } = deps.settings
  if (config.savesOffered === true || !config.paths.dataDir) return false
  try {
    if ((await deps.commands.currentSave(config.paths.dataDir)).slots > 0) return false
  } catch {
    return false
  }
  await deps.saves.find()
  if (deps.saves.sources.length === 0 || deps.settings.config.savesOffered === true) return false
  const id = deps.notices.push({
    tone: 'info',
    key: 'saves-offer',
    title: t('saves.offer.title'),
    actions: [
      {
        label: t('saves.offer.open'),
        onclick: () => {
          deps.settings.markSavesOffered()
          deps.saves.requestReveal()
          deps.open()
          deps.notices.dismiss(id)
        },
      },
    ],
    ondismiss: () => deps.settings.markSavesOffered(),
  })
  return true
}
