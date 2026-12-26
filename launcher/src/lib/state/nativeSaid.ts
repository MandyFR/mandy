import { t } from '../i18n/index.svelte'

// Why the usual engine played although the native one was chosen (`ProcessStatus.nativeUnused`), in the player's language
// when it is one of the reasons known (`native/apps/game/src/play.rs`, `apps/leonida/src/native.rs`); else as it was said.

const ROOM = /^getting ready takes (\d+) GB on the disk of (.+), and (\d+) are free$/
const DRIVE = /^([a-z]:|\\\\[^\\]+\\[^\\]+)/i

export function nativeSaid(why: string): string {
  const room = ROOM.exec(why)
  if (room) {
    const [, needed = '', folder = '', free = ''] = room
    return t('native.unused.room', { needed, free, drive: DRIVE.exec(folder)?.[1] ?? folder })
  }
  if (why.startsWith('this is another version of the game')) return t('native.unused.version')
  if (/(is not there|is missing)$/.test(why)) return t('native.unused.files')
  if (/running already/.test(why)) return t('native.unused.running')
  if (why.startsWith('the saves could not be copied first')) {
    return t('native.unused.saves', { reason: why.replace(/^.*does not touch them: /, '') })
  }
  const lacks = /^(.+?) does not have (.+)$/.exec(why)
  if (lacks) return t('native.unused.card', { card: lacks[1] ?? '', what: lacks[2] ?? '' })
  if (why === 'this PC has no graphics card') return t('said.card.none')
  if (why.startsWith("the game's shaders were not made ready")) return t('native.unused.shaders')
  return t('native.unused.other', { reason: /[.!?…]$/.test(why) ? why : `${why}.` })
}
