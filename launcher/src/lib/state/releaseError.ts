import { t } from '../i18n/index.svelte'
import { messageOf } from '../util'

/** Where Mandy was last known to be, when the backend adds it to an update check that nobody answers. */
function knownAddresses(message: string): string {
  const addresses = /^\[[a-z-]+\] at ([^;]+);/.exec(message)?.[1]
  return addresses === undefined ? '' : ` ${t('update.addresses', { addresses })}`
}

/**
 * Nobody answers (Mandy's sites are out, or this PC is offline), or this launcher was built without any address to ask.
 * The game does not need them.
 */
export function sitesSilent(error: unknown): boolean {
  return /^\[(unreachable|no-places)\] /.test(messageOf(error))
}

/**
 * What a failed update check, update or standalone install says. When the places Mandy is published at give no
 * release to take, the backend starts its message with a code (updater.rs `NoRelease`), as it
 * does for what stops the files on this PC (replace.rs `code`) and when the game runs: the player's language has a
 * sentence for each. Any other message is shown as it is.
 */
export function releaseError(error: unknown): string {
  const message = messageOf(error)
  switch (/^\[([a-z-]+)\] /.exec(message)?.[1]) {
    case 'unreachable':
      return t('update.error.unreachable') + knownAddresses(message)
    case 'no-places':
      return t('update.error.no_places')
    case 'not-mandy':
      return t('zip.not_mandy')
    case 'rate-limited':
      return t('update.error.rate_limited')
    case 'files-differ':
      return t('update.error.files_differ')
    case 'game-running':
      return t('update.error.game_running')
    case 'disk-full':
      return t('update.error.disk_full')
    case 'in-use':
      return t('update.error.in_use', { file: /^\[in-use\] ([^:]+): /.exec(message)?.[1] ?? '' })
    case 'no-access':
      return t('update.error.no_access')
    case 'mac-place':
      return t('update.error.mac_place')
    case 'mac-kept':
      return t('update.error.mac_kept')
    case 'not-available':
      return t('update.error.not_available')
    default:
      return message
  }
}
