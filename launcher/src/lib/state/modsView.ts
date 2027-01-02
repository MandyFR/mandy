import type { ModChangeKind, ModKind, ModProgress, ModStatus, ModTexts, ModWaits, OwnKeyUse } from '../backend/types'
import type { Lang, MessageId } from '../i18n/index.svelte'

/** The kinds in the order of the page. */
export const KIND_ORDER: readonly ModKind[] = [
  'menu',
  'driving',
  'camera',
  'picture',
  'sound',
  'world',
  'comfort',
  'multiplayer',
]

// Written out in full so that `pnpm i18n` sees every id.
export const KIND_LABEL: Record<ModKind, MessageId> = {
  menu: 'mods.kind.menu',
  driving: 'mods.kind.driving',
  camera: 'mods.kind.camera',
  picture: 'mods.kind.picture',
  sound: 'mods.kind.sound',
  world: 'mods.kind.world',
  comfort: 'mods.kind.comfort',
  multiplayer: 'mods.kind.multiplayer',
}

/** The kinds that have a mod, in the page's order: the filters it offers. */
export function kindsOf(mods: readonly ModStatus[]): ModKind[] {
  return KIND_ORDER.filter((kind) => mods.some((mod) => mod.kind === kind))
}

/** The sections of the page, in its order. */
export const SECTIONS = ['installed', 'browse', 'updates', 'profiles', 'recovery', 'order'] as const
export type ModSection = (typeof SECTIONS)[number]

/** What the last change was, in a sentence with the mod's name. */
// Written out in full so that `pnpm i18n` sees every id.
export const CHANGE_TEXT: Record<ModChangeKind, MessageId> = {
  install: 'mods.undo.install',
  update: 'mods.undo.update',
  remove: 'mods.undo.remove',
  on: 'mods.undo.on',
  off: 'mods.undo.off',
  import: 'mods.undo.import',
  adopt: 'mods.undo.adopt',
  back: 'mods.undo.back',
  settings: 'mods.undo.settings',
  good: 'mods.undo.good',
}

/** Without capitals and accents, as the search compares. */
const plain = (text: string): string => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** Whether every word of `query` is in one of `texts` (a mod's names and its files). */
export function found(query: string, texts: readonly string[]): boolean {
  const all = plain(texts.join('\n'))
  return plain(query)
    .split(/\s+/)
    .every((word) => all.includes(word))
}

/** What a player looks for: what they have, what the maintainers tried, what they did not, what cannot be had yet. */
export type ModShelf = 'here' | 'ready' | 'untried' | 'waiting'

export function shelfOf(mod: ModStatus): ModShelf {
  if (mod.state !== 'notInstalled') return 'here'
  if (mod.pending) return 'waiting'
  return mod.tried === null ? 'untried' : 'ready'
}

export type Shelves = Record<ModShelf, ModStatus[]>

/** The mods of `kind` (null: all) on their shelves, by kind and name; what the player has, tried ones first. */
export function shelve(mods: readonly ModStatus[], kind: ModKind | null): Shelves {
  const sorted = mods
    .filter((mod) => kind === null || mod.kind === kind)
    .sort(
      (a, b) =>
        Number(b.tried !== null) - Number(a.tried !== null) ||
        KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) ||
        a.name.localeCompare(b.name),
    )
  const on = (shelf: ModShelf): ModStatus[] => sorted.filter((mod) => shelfOf(mod) === shelf)
  return { here: on('here'), ready: on('ready'), untried: on('untried'), waiting: on('waiting') }
}

/** The catalogue's text in the window's language (English when that one is empty). */
export function describe(texts: ModTexts, lang: Lang): string {
  const own = texts[lang]?.trim()
  return own ? own : texts.en
}

/** What a mod's row offers: the main button (none, install, update or repair), a Remove, and its state's words. */
export interface ModRowModel {
  /** The main button; null when there is none. */
  primary: 'install' | 'update' | 'repair' | null
  /** The launcher wrote this mod's files: it can remove them. */
  removable: boolean
  /** The catalogue has no checked hash for it yet: the card says why instead of offering it. */
  waiting: boolean
  /** The state the row says. */
  state: MessageId
  tone: 'ok' | 'warn' | 'idle'
}

// Written out in full so that `pnpm i18n` sees every id.
const STATE_LABEL: Record<ModStatus['state'], MessageId> = {
  notInstalled: 'mods.state.not_installed',
  installed: 'mods.state.installed',
  update: 'mods.state.update',
  changed: 'mods.state.changed',
  byHand: 'mods.state.by_hand',
}

/** Why a mod waits, in the player's words. */
export const WAITS_TEXT: Record<ModWaits, MessageId> = {
  trial: 'mods.wait.trial',
  source: 'mods.wait.source',
}

export function modRow(mod: ModStatus): ModRowModel {
  const removable = mod.state === 'installed' || mod.state === 'update' || mod.state === 'changed'
  const wanted: ModRowModel['primary'] = mod.withdrawn
    ? null
    : mod.state === 'notInstalled'
      ? 'install'
      : mod.state === 'update'
        ? 'update'
        : mod.state === 'changed'
          ? 'repair'
          : null
  // A download needs a checked hash.
  const waiting = mod.pending && wanted !== null
  const tone: ModRowModel['tone'] =
    mod.withdrawn || mod.state === 'update' || mod.state === 'changed'
      ? 'warn'
      : mod.state === 'installed'
        ? 'ok'
        : 'idle'
  return { primary: waiting ? null : wanted, removable, waiting, state: STATE_LABEL[mod.state], tone }
}

/** The name the page gives the mods `ids`, one after the other. */
export function namesOf(ids: readonly string[], all: readonly ModStatus[]): string {
  return ids.map((id) => all.find((mod) => mod.id === id)?.name ?? id).join(', ')
}

/** Why a mod the player has does nothing: one it runs on is not there, or is off. */
export interface ModLack {
  how: 'missing' | 'off'
  /** What it runs on. */
  mods: ModStatus[]
  names: string
}

/** Null while the mod is off, not there, or has all it needs. */
export function lackOf(mod: ModStatus, all: readonly ModStatus[]): ModLack | null {
  if (mod.state === 'notInstalled' || mod.off || mod.missingNeeds.length === 0) return null
  const mods = all.filter((other) => mod.missingMods.includes(other.id))
  const how = mods.length > 0 && mods.every((other) => other.off) ? 'off' : 'missing'
  // The files are named when no mod of the catalogue brings them, or when the player put that mod there without them.
  const names =
    mods.length > 0 && !mods.some((other) => other.state === 'byHand' && !other.off)
      ? namesOf(mod.missingMods, all)
      : mod.missingNeeds.join(', ')
  return { how, mods, names }
}

/** The mods of the folder that need `mod`: they stop with it. */
export function dependantsOf(mod: ModStatus, all: readonly ModStatus[]): ModStatus[] {
  return all.filter((other) => other.state !== 'notInstalled' && other.needsMods.includes(mod.id))
}

/** What `mod` runs on and the player put there by hand: its version is not known. */
export function unknownBase(mod: ModStatus, all: readonly ModStatus[]): ModStatus | null {
  return all.find((other) => other.state === 'byHand' && !other.off && mod.needsMods.includes(other.id)) ?? null
}

// Written out in full so that `pnpm i18n` sees every id.
const OWN_KEY: Record<OwnKeyUse, MessageId> = {
  menu: 'mods.clash.menu',
  panel: 'mods.clash.panel',
  trainer: 'mods.clash.trainer',
  onFoot: 'mods.clash.on_foot',
  mouse: 'mods.clash.mouse',
  firstPerson: 'mods.clash.first_person',
  vehicleCamera: 'mods.clash.vehicle_camera',
  online: 'mods.clash.online',
  game: 'mods.clash.game',
}

/** The keys of the mod that already do something: one sentence for each thing they do. */
export function clashLines(
  mod: ModStatus,
  all: readonly ModStatus[],
): { id: MessageId; keys: string[]; name: string }[] {
  const lines: { id: MessageId; keys: string[]; name: string }[] = []
  for (const clash of mod.clashes) {
    const id: MessageId = clash.ours ? OWN_KEY[clash.ours] : 'mods.clash.mod'
    const name = clash.with ? namesOf([clash.with], all) : ''
    const line = lines.find((other) => other.id === id && other.name === name)
    if (line) line.keys.push(clash.key)
    else lines.push({ id, keys: [clash.key], name })
  }
  return lines
}

/** The keys whose name changes with the language; the others are written as they are. */
const KEY_NAME: Partial<Record<string, MessageId>> = {
  Ctrl: 'mods.key.ctrl',
  Delete: 'mods.key.delete',
  End: 'mods.key.end',
  Home: 'mods.key.home',
  Insert: 'mods.key.insert',
  PageDown: 'mods.key.page_down',
  PageUp: 'mods.key.page_up',
  Shift: 'mods.key.shift',
}

/** Keys as they are written on the player's keyboard: "Ctrl + Shift + M", "M, F6". */
export function keyText(keys: string, say: (id: MessageId) => string): string {
  return keys.replace(/[^\s,+]+/g, (key) => {
    const id = KEY_NAME[key]
    return id ? say(id) : key
  })
}

/**
 * The mods to install or turn on before `mod` because they bring what it lacks, when the launcher can do it for every
 * one of them; none when nothing is missing, or when one is there already in a way neither would mend.
 */
export function comesWith(mod: ModStatus, all: readonly ModStatus[]): ModStatus[] {
  const others = mod.missingMods.map((id) => all.find((other) => other.id === id))
  const able = others.every((other) => other !== undefined && (other.off || modRow(other).primary !== null))
  return able ? (others as ModStatus[]) : []
}

/**
 * How far an install is (0 to 1), over the downloads of the mods of `chain`, one after the other; null when the size of
 * the one under way is not known.
 */
export function chainShare(progress: ModProgress | null, chain: readonly ModStatus[]): number | null {
  const at = chain.findIndex((mod) => mod.id === progress?.id)
  if (!progress?.total || at < 0) return null
  const sizes = chain.map((mod) => Math.max(1, mod.size))
  const before = sizes.slice(0, at).reduce((sum, size) => sum + size, 0)
  const all = sizes.reduce((sum, size) => sum + size, 0)
  const here = Math.min(1, Math.max(0, progress.bytes / progress.total))
  return (before + here * (sizes[at] as number)) / all
}

/** The counts the page's head says: there (whoever put it there), ready to install, and not to be had yet. */
export function modsSummary(mods: readonly ModStatus[]): { installed: number; available: number; waiting: number } {
  const { here, ready, untried, waiting } = shelve(mods, null)
  return { installed: here.length, available: ready.length + untried.length, waiting: waiting.length }
}
