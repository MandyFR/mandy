import type { Config } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { Notice } from './notices.svelte'

export interface HdrLeftOffDeps {
  settings: { readonly config: Config; markHdrSaid(): void }
  notices: { push(notice: Omit<Notice, 'id'>): string; dismiss(id: string): void }
  /** Opens SETTINGS on Display, where the switch is. */
  open: () => void
}

/**
 * HDR was the launcher's own until 2.2.0, and went over F1's. A player who had it on here and off in F1 finds it off
 * (config.rs `move_hdr`): a notice says so and leads to the switch, at each start until it is closed or used.
 */
export function sayHdrLeftOff(deps: HdrLeftOffDeps): void {
  if (!deps.settings.config.hdrLeftOff) return
  const id = deps.notices.push({
    tone: 'warn',
    key: 'hdr-left-off',
    title: t('hdr.left_off.title'),
    body: t('hdr.left_off.body'),
    actions: [
      {
        label: t('nav.settings'),
        onclick: () => {
          deps.open()
          deps.notices.dismiss(id)
        },
      },
    ],
    ondismiss: () => deps.settings.markHdrSaid(),
  })
}
