import type { ModKind, ModProgress, ModStatus, ModTexts } from '../backend/types'
import type { Lang, MessageId } from '../i18n/index.svelte'

/** The kinds in the order of the page. */
export const KIND_ORDER: readonly ModKind[] = ['menu', 'camera', 'picture', 'scripts', 'world', 'multiplayer']

// Written out in full so that `pnpm i18n` sees every id.
export const KIND_LABEL: Record<ModKind, MessageId> = {
  menu: 'mods.kind.menu',
  camera: 'mods.kind.camera',
  picture: 'mods.kind.picture',
  scripts: 'mods.kind.scripts',
  world: 'mods.kind.world',
  multiplayer: 'mods.kind.multiplayer',
}

export interface ModGroup {
  kind: ModKind
  mods: ModStatus[]
}

/** The mods by kind, in the page's order, each kind's mods by name; a kind without mods is left out. */
export function groupMods(mods: readonly ModStatus[]): ModGroup[] {
  return KIND_ORDER.map((kind) => ({
    kind,
    mods: mods.filter((m) => m.kind === kind).sort((a, b) => a.name.localeCompare(b.name)),
  })).filter((group) => group.mods.length > 0)
}

/** The catalogue's description in the window's language (English when that one is empty). */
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
  /** The catalogue has no checked hash for it yet: "Coming soon" stands where the download button would be. */
  soon: boolean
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
  // A download needs a checked hash: without one the row says so instead of offering it.
  const soon = mod.pending && wanted !== null
  const tone: ModRowModel['tone'] =
    mod.withdrawn || mod.state === 'update' || mod.state === 'changed'
      ? 'warn'
      : mod.state === 'installed'
        ? 'ok'
        : 'idle'
  return { primary: soon ? null : wanted, removable, soon, state: STATE_LABEL[mod.state], tone }
}

/** How far a download is (0 to 1); null when its size is not known. */
export function progressShare(progress: ModProgress | null, id: string): number | null {
  if (!progress || progress.id !== id || !progress.total) return null
  return Math.min(1, Math.max(0, progress.bytes / progress.total))
}

/** The counts the page's head says: installed by the launcher (current or not), and ready to install. */
export function modsSummary(mods: readonly ModStatus[]): { installed: number; available: number; soon: number } {
  let installed = 0
  let available = 0
  let soon = 0
  for (const mod of mods) {
    if (mod.state === 'installed' || mod.state === 'update' || mod.state === 'changed') installed++
    else if (mod.state === 'notInstalled') {
      if (mod.pending) soon++
      else available++
    }
  }
  return { installed, available, soon }
}
