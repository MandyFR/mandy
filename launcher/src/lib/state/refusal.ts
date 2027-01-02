import { t, tBackend } from '../i18n/index.svelte'
import { messageOf } from '../util'

/**
 * Why the backend did not download or change something: the player's language has a sentence for the codes it starts with
 * (runtimes.rs `told_offline`, main.rs `mod_operation`) and for the texts it is known to send; any other is shown as it is.
 */
export function refusal(error: unknown): string {
  const message = messageOf(error)
  switch (/^\[([a-z-]+)\] /.exec(message)?.[1]) {
    case 'offline':
      return t('download.offline')
    case 'game-running':
      return t('mods.game_running')
    case 'other-mod':
      return t('mods.import.other_mod')
    case 'mod-changed':
      return t('mods.import.changed')
    case 'mod-value':
      return t('mods.settings.value')
    case 'mod-since':
      return t('mods.since')
    default:
      return tBackend(message)
  }
}
