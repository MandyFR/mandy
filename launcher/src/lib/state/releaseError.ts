import { t } from '../i18n/index.svelte'
import { messageOf } from '../util'

/**
 * What a failed update check, update or standalone install says. When GitHub, the one source for versions and checksums,
 * cannot be reached or refuses requests for now, the backend starts its message with a code (updater.rs `NoMetadata`):
 * the player's language has a sentence for each. Any other message is shown as it is.
 */
export function releaseError(error: unknown): string {
  const message = messageOf(error)
  switch (/^\[([a-z-]+)\] /.exec(message)?.[1]) {
    case 'github-unreachable':
      return t('update.error.github_unreachable')
    case 'github-rate-limited':
      return t('update.error.github_rate_limited')
    default:
      return message
  }
}
