import type { StartCheck } from '../backend/types'
import { formatBytes, formatCount } from '../i18n/format'
import { t, tn } from '../i18n/index.svelte'
import { gameSaid } from './gameSaid'
import type { StoreNotice } from './notify'

const GB = 1024 ** 3

/** What the player is asked before a start, and says yes or nothing to; or why there is none (`stop`). */
export interface StartQuestion {
  /** What it is about: a yes holds for the same thing while the launcher is open. */
  about: string
  title: string
  body: string
  /** There is nothing to start here: another folder is the only way on. */
  stop?: true
  /** PC SETUP has the remedy: a button goes there. */
  setup?: true
  /** A yes holds for good, for as long as it is about the same thing (`acceptedForGood`). */
  forGood?: true
}

/** Where the last yes that holds for good is kept: this PC's own, like the window's other marks. */
const ACCEPTED_KEY = 'mandy.startAccepted'

/** The player said yes to this one, in this opening of the launcher or one before. */
export function acceptedForGood(about: string): boolean {
  try {
    return window.localStorage.getItem(ACCEPTED_KEY) === about
  } catch {
    return false
  }
}

export function acceptForGood(about: string): void {
  try {
    window.localStorage.setItem(ACCEPTED_KEY, about)
  } catch {
    // Not kept: it is asked again at the next opening.
  }
}

type Memory = NonNullable<StartCheck['memory']>

function memoryQuestion({ why, has, needed, drive }: Memory): StartQuestion {
  const sizes = { has: formatCount(Math.floor(has / GB)), needed: formatCount(Math.ceil(needed / GB)) }
  const body =
    why === 'setting'
      ? t('start.memory.setting', { ...sizes, page: t('nav.setup') })
      : why === 'restart'
        ? t('start.memory.restart', sizes)
        : t('start.memory.drive', { ...sizes, drive })
  return {
    about: `memory ${why} ${sizes.has}`,
    title: t('start.memory.title'),
    body,
    ...(why === 'setting' && { setup: true as const }),
    forGood: true,
  }
}

/**
 * The questions a check raises before a start of `kind`, in the order they are asked; none when the start is clear. The
 * memory is the game's: preparing the shaders alone takes a quarter of it. `native`: the native engine is chosen, whose
 * preparation is another one.
 */
export function startQuestions(
  check: StartCheck,
  kind: 'play' | 'shaders' = 'play',
  folder: string = '',
  native: boolean = false,
): StartQuestion[] {
  const questions: StartQuestion[] = []
  const names = check.missing.join(', ') + (check.missingCount > check.missing.length ? '…' : '')
  if (check.notTheGame) {
    const all = formatCount(check.archives)
    const body = tn('start.no_game.body', check.missingCount, { names, all, folder })
    return [{ about: 'game', title: t('start.no_game.title'), body, stop: true }]
  }
  if (check.missingCount > 0) {
    questions.push({
      about: `files ${check.missingCount} ${names}`,
      title: t('start.files.title'),
      body: tn('start.files.body', check.missingCount, { names }),
    })
  }
  if (check.short) {
    questions.push({
      about: `short ${check.short}`,
      title: t('start.no_game.title'),
      body: t('play.notice.short_file', { file: check.short }),
    })
  }
  if (check.memory && kind === 'play') questions.push(memoryQuestion(check.memory))
  if (check.room) {
    const { drive, free, needed } = check.room
    questions.push({
      about: `room ${drive}${native ? ' native' : ''}`,
      title: t(native ? 'native.room.title' : 'start.room.title'),
      body: t(native ? 'native.room' : 'start.room.body', {
        drive,
        free: formatBytes(free),
        needed: formatBytes(Math.ceil(needed / GB) * GB),
      }),
    })
  }
  return questions
}

/** The most missing files a notice names. */
const NAMED = 3

/** What is said of the packages' files that are not in Mandy's `folder`: the game starts, without what needs them. */
export function goneNotice(files: string[], folder: string): StoreNotice {
  const names = files.slice(0, NAMED).join(', ') + (files.length > NAMED ? '…' : '')
  return {
    tone: 'warn',
    title: t('start.gone.title'),
    body: t('start.gone.body', { folder, names }),
    key: 'run.files_gone',
  }
}

/** Why the shaders were not prepared (`ProcessStatus.unmadeWhy`): a drive without the room, or the game's own words. */
export function unmadeWhy(why: string): string {
  const room = /^drive (.+) lacks ([\d.]+) GB for the shaders$/.exec(why)
  if (!room) return gameSaid(why)
  return t('start.room.lacks', { drive: room[1] ?? '', size: formatBytes(Number(room[2]) * GB) })
}
