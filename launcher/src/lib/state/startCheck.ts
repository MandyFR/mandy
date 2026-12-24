import type { StartCheck } from '../backend/types'
import { formatBytes } from '../i18n/format'
import { t, tn } from '../i18n/index.svelte'
import { gameSaid } from './gameSaid'
import type { StoreNotice } from './notify'

const GB = 1024 ** 3

/** What the player is asked before a start, and says yes or nothing to. */
export interface StartQuestion {
  /** What it is about: a yes holds for the same thing while the launcher is open. */
  about: string
  title: string
  body: string
}

/** The questions a check raises, in the order they are asked; none when the start is clear. */
export function startQuestions(check: StartCheck): StartQuestion[] {
  const questions: StartQuestion[] = []
  if (check.missingCount > 0) {
    const names = check.missing.join(', ') + (check.missingCount > check.missing.length ? '…' : '')
    questions.push({
      about: `files ${check.missingCount} ${names}`,
      title: t('start.files.title'),
      body: tn('start.files.body', check.missingCount, { names }),
    })
  }
  if (check.room) {
    const { drive, free, needed } = check.room
    questions.push({
      about: `room ${drive}`,
      title: t('start.room.title'),
      body: t('start.room.body', { drive, free: formatBytes(free), needed: formatBytes(Math.ceil(needed / GB) * GB) }),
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
