import type { SaveSource } from '../backend/types'
import { i18n, LOCALES, t } from '../i18n/index.svelte'
import { messageOf } from '../util'
import type { Notify } from './notify'
import type { SavesStore } from './saves.svelte'

// What a list of the saves found says of each: the first steps' own and the panel of PC SETUP and PLAY.

const lastPart = (label: string): string => label.split(/[\\/]/).filter(Boolean).pop() ?? label

/** A save's date, with its time where two of a day may be told apart. */
export function saveDate(seconds: number, time: boolean): string {
  if (seconds <= 0) return t('setup.saves.unknown_date')
  return new Intl.DateTimeFormat(LOCALES[i18n.lang], {
    day: '2-digit',
    month: '2-digit',
    year: '2-digit',
    ...(time ? { hour: '2-digit', minute: '2-digit' } : {}),
  }).format(seconds * 1000)
}

/** The copies whose folders are named by their date: of before an online game, and before the native engine. */
export const isDated = (source: SaveSource): boolean => source.kind === 'beforeOnline' || source.kind === 'beforeNative'

/** When one of those copies was made: its folder's name says it in this PC's time, else its own date. */
export function madeAt(source: SaveSource): number {
  const at = /^(\d{4})-(\d\d)-(\d\d)_(\d\d)(\d\d)/.exec(source.label)
  if (!at) return source.copied
  const [year, month, day, hour, minute] = at.slice(1).map(Number) as [number, number, number, number, number]
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000
}

/** The source's name: an install by its own, a copy by its date, a folder by its name as it is on the disk. */
export function sourceName(source: SaveSource): string {
  switch (source.kind) {
    case 'mandy15':
      return 'Mandy 1.5'
    case 'mandy2':
      return 'Mandy 2'
    case 'before':
      return t('setup.saves.before', { folder: lastPart(source.label) })
    case 'mandyCopy':
      return t('setup.saves.copy', { when: saveDate(source.copied, false) })
    case 'beforeOnline':
      return t('setup.saves.before_online', { when: saveDate(madeAt(source), true) })
    case 'beforeNative':
      return t('setup.saves.before_native', { when: saveDate(madeAt(source), true) })
    case 'setAside':
      return t('setup.saves.set_aside')
    case 'vodka':
      return t('setup.saves.other_port')
    default:
      return source.label
  }
}

/** A found folder's name as a row shows it: its last part (`Leonida-beta\\data-dada` shows `data-dada`), which tells two
 * sources of one parent apart; the whole name stays in the row's tooltip. */
export const shortName = (source: SaveSource): string =>
  source.kind === 'folder' || source.kind === 'chosen' ? lastPart(sourceName(source)) : sourceName(source)

/** The folder shown under a source: its data folder (the saves folder itself for a copy). */
export const shownFolder = (saves: string): string => saves.replace(/[\\/]7952987A[\\/]saves$/i, '')

/** That folder in two parts: the end, which tells one program's from another's, and what may be cut before it. */
export function folderParts(saves: string): [string, string] {
  const folder = shownFolder(saves)
  const [, start = '', end = folder] = /^(.*[\\/])([^\\/]+[\\/][^\\/]+)$/.exec(folder) ?? []
  return [start, end]
}

/** Whether `dir` is `top` or in it, as Windows compares them; a drive comes with its backslash. */
function isUnder(dir: string, top: string): boolean {
  const whole = (path: string) => `${path.replace(/[\\/]+$/, '')}\\`.replaceAll('/', '\\').toLowerCase()
  return whole(dir).startsWith(whole(top))
}

/** Why the folder the player picked gave no save to choose, `listed` of those in the list being in it. */
function whyNothing(folder: string, listed: number, dataDir: string): string {
  if (listed > 1) return t('setup.saves.browse_listed', { folder })
  const own = `${dataDir}\\7952987A`
  const [, parent = '', name = ''] = /([^\\/]*[\\/][^\\/]*)[\\/]([^\\/]+)[\\/]?$/.exec(folder) ?? []
  // Only the whole copies of before an online game have the name the game gives them; it makes them as `<name>.new`.
  const copy = /^saves-\d{4}-\d\d-\d\d_\d{6}(\.new)?$/i.exec(name)
  if (copy?.[1] || (/^7952987A[\\/]online$/i.test(parent) && !copy)) return t('setup.saves.browse_half')
  // The saves in use: picked themselves, or by the data folder that holds them, or by the folder above that one.
  const holds = [folder, `${folder}\\data`].some((dir) => isUnder(own, dir) && isUnder(dir, dataDir))
  if (holds || isUnder(folder, `${own}\\saves`)) return t('setup.saves.refused.own')
  return t('setup.saves.browse_none', { folder })
}

/**
 * The player picks a folder with saves: the source to choose then, or why that folder gives none (`nothing`); null when
 * they picked nothing, or the window could not be opened (said in a notice).
 */
export async function pickSaves(deps: {
  saves: Pick<SavesStore, 'find' | 'sources' | 'error'>
  dialogs: { pickFolder(from: string | undefined, title: string): Promise<string | null> }
  notify: Notify
  dataDir: string
}): Promise<{ picked: string | null; nothing: string | null } | null> {
  const { saves, dataDir } = deps
  try {
    const folder = await deps.dialogs.pickFolder(dataDir, t('setup.saves.browse'))
    if (!folder) return null
    await saves.find(folder)
    // Another folder's saves come under their own name; one found already is known by its place.
    const under = saves.sources.filter((source) => isUnder(source.savesDir, folder))
    const picked =
      saves.sources.find((source) => source.kind === 'chosen') ?? (under.length === 1 ? under[0] : undefined)
    return {
      picked: picked?.savesDir ?? null,
      nothing: picked ? null : (saves.error ?? whyNothing(folder, under.length, dataDir)),
    }
  } catch (error) {
    deps.notify({ tone: 'error', title: t('setup.saves.browse_failed'), body: messageOf(error) })
    return null
  }
}
