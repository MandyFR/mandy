import type { Config } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notice } from './notices.svelte'

export interface CountSaidDeps {
  /** This launcher counts games at all (`Bootstrap.liveCount`). */
  liveCount: boolean
  settings: { readonly config: Config; setCountPlays(on: boolean): void; markCountSaid(): void }
  notices: { push(notice: Omit<Notice, 'id'>): string; dismiss(id: string): void }
}

/**
 * Says once that the player is among those PLAY counts, and what is sent, with a button to say no. It comes before their
 * first game with this launcher, stays until it is closed or used (`countSaid`), and is not for who said no already.
 */
export function sayCounted({ liveCount, settings, notices }: CountSaidDeps): void {
  if (!liveCount || settings.config.countSaid === true || settings.config.countPlays === false) return
  const id = notices.push({
    tone: 'info',
    key: 'count-said',
    title: t('count.said.title'),
    body: t('count.said.body'),
    actions: [
      { label: t('count.said.ok'), onclick: () => notices.dismiss(id) },
      {
        label: t('count.said.no'),
        onclick: () => {
          settings.setCountPlays(false)
          notices.dismiss(id)
        },
      },
    ],
    ondismiss: () => settings.markCountSaid(),
  })
}
