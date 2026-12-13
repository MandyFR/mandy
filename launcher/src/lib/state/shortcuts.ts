import type { Commands } from '../backend'
import { t } from '../i18n/index.svelte'
import { messageOf } from '../util'
import type { Notify } from './notify'

/**
 * Makes the Desktop and Start menu shortcuts (Mandy.lnk, to the launcher's exe where it is now): the first start's Yes
 * and the button of SETTINGS › Game & Paths. Says how it went in a notice; never rejects. True when both were made.
 */
export async function createShortcuts(commands: Pick<Commands, 'createShortcuts'>, notify: Notify): Promise<boolean> {
  try {
    await commands.createShortcuts()
    notify({ tone: 'info', title: t('shortcuts.done'), key: 'shortcuts' })
    return true
  } catch (error) {
    notify({ tone: 'error', title: t('shortcuts.failed'), body: messageOf(error), key: 'shortcuts' })
    return false
  }
}
