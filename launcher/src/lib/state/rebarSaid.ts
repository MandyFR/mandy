import type { Hardware } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notice } from './notices.svelte'

/** What was said, by the state: a card changed for another one, or a BIOS changed, is told again. */
const SAID_KEY = 'mandy.rebarSaid'

export interface RebarSaidDeps {
  hardware: Pick<Hardware, 'rebar'> | null
  notices: { push(notice: Omit<Notice, 'id'>): string; dismiss(id: string): void }
  /** Opens PC SETUP, whose row says more. */
  open: () => void
  storage?: Pick<Storage, 'getItem' | 'setItem'>
}

/**
 * Says once that the card has no Resizable BAR, or that it is off: other launchers refuse such a card, this one runs the
 * game on it, and the player should hear both. It stays until it is closed or used.
 */
export function sayRebar({ hardware, notices, open, storage = window.localStorage }: RebarSaidDeps): void {
  const state = hardware?.rebar
  if (state !== 'never' && state !== 'off') return
  try {
    if (storage.getItem(SAID_KEY) === state) return
  } catch {
    // (Nothing can be kept: it is said at each start.)
  }
  const id = notices.push({
    tone: 'info',
    key: 'rebar-said',
    title: t(state === 'never' ? 'rebar.never.title' : 'rebar.off.title'),
    body: t(state === 'never' ? 'rebar.never.body' : 'rebar.off.body'),
    actions: [
      {
        label: t('nav.setup'),
        onclick: () => {
          open()
          notices.dismiss(id)
        },
      },
    ],
    ondismiss: () => {
      try {
        storage.setItem(SAID_KEY, state)
      } catch {
        // (Said again at the next start.)
      }
    },
  })
}
