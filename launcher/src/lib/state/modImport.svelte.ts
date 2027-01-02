import type { Commands, Dialogs } from '../backend'
import type { Config, ListedMod, ModLook, ModRefusal } from '../backend/types'
import type { FileDrag } from '../backend/window'
import { t } from '../i18n/index.svelte'
import type { ModsStore } from './mods.svelte'
import type { Notify } from './notify'
import { refusal } from './refusal'

export type ModImportState =
  | { kind: 'idle' }
  /** Something is held over the Mods page. */
  | { kind: 'over' }
  | { kind: 'looking' }
  /** What the mod is and what would be written; the player says whether it goes in. */
  | { kind: 'asked'; look: ModLook }
  | { kind: 'importing'; look: ModLook }
  | { kind: 'refused'; refusal: ModRefusal }

export interface ModImportDeps {
  commands: Pick<Commands, 'lookAtMod'>
  dialogs: Pick<Dialogs, 'pickFiles' | 'pickFolder'>
  config: () => Config
  mods: Pick<ModsStore, 'blocked' | 'import'>
  /** What was given is Mandy itself. */
  mandy: (paths: string[]) => void
  notify: Notify
}

const KEY = 'mod-import'

/**
 * A mod the player has from elsewhere: dropped on the Mods page, or picked there. It is looked at first (what is in it,
 * where its files would go), and nothing is written before the player says so.
 */
export class ModImportStore {
  #state = $state.raw<ModImportState>({ kind: 'idle' })
  /** The mod of the catalogue the player asked to see; the Mods page shows it. */
  #wanted = $state<string | null>(null)
  #done: (() => void) | null = null
  readonly #deps: ModImportDeps

  constructor(deps: ModImportDeps) {
    this.#deps = deps
  }

  get state(): ModImportState {
    return this.#state
  }

  get wanted(): string | null {
    return this.#wanted
  }

  /** A mod is being looked at, or what is said of it waits for an answer. */
  get asking(): boolean {
    return this.#state.kind !== 'idle' && this.#state.kind !== 'over'
  }

  drag(drag: FileDrag): void {
    if (this.asking) return
    this.#state = drag.kind === 'over' ? { kind: 'over' } : { kind: 'idle' }
    if (drag.kind === 'drop' && drag.paths.length > 0) void this.look(drag.paths)
  }

  /** The formats the launcher does not open can be picked too: it then says what to do with them. */
  pickFiles(): Promise<void> {
    const filter = [{ name: 'Mods', extensions: ['zip', 'dll', 'asi', 'luau', 'rar', '7z'] }]
    return this.#pick(() => this.#deps.dialogs.pickFiles(filter))
  }

  pickFolder(): Promise<void> {
    return this.#pick(async () => {
      const picked = await this.#deps.dialogs.pickFolder(undefined, t('mods.import.folder'))
      return picked === null ? [] : [picked]
    })
  }

  /** `done`: told once what is given is no longer needed, whatever the player answered. */
  async look(paths: string[], done?: () => void): Promise<void> {
    if (this.asking || this.#blocked()) {
      done?.()
      return
    }
    this.#done = done ?? null
    this.#state = { kind: 'looking' }
    try {
      const answer = await this.#deps.commands.lookAtMod(this.#deps.config().paths.leonidaExe, paths)
      if (answer.kind === 'ready') this.#state = { kind: 'asked', look: answer.look }
      else if (answer.refusal.why === 'mandy' && paths.length === 1 && /\.zip$/i.test(paths[0]!)) {
        this.#state = { kind: 'idle' }
        this.#deps.mandy(paths)
      } else this.#state = { kind: 'refused', refusal: answer.refusal }
    } catch (error) {
      this.#end()
      this.#fail(error)
    }
  }

  /** The player said yes to what is shown. */
  async import(): Promise<void> {
    if (this.#state.kind !== 'asked' || this.#blocked()) return
    const { look } = this.#state
    this.#state = { kind: 'importing', look }
    await this.#deps.mods.import(look.name, look.digest)
    this.#end()
  }

  close(): void {
    if (this.#state.kind === 'asked' || this.#state.kind === 'refused') this.#end()
  }

  #end(): void {
    this.#state = { kind: 'idle' }
    this.#done?.()
    this.#done = null
  }

  /** Closes the refusal and shows the mod of the catalogue it names. */
  see(mod: ListedMod): void {
    this.close()
    this.#wanted = mod.id
  }

  /** The page shows it. */
  seen(): void {
    this.#wanted = null
  }

  async #pick(ask: () => Promise<string[]>): Promise<void> {
    if (this.asking || this.#blocked()) return
    try {
      const picked = await ask()
      if (picked.length > 0) await this.look(picked)
    } catch (error) {
      this.#fail(error)
    }
  }

  /** Nothing can change in the mods folder now: said, and nothing is done. */
  #blocked(): boolean {
    const why = this.#deps.mods.blocked
    if (why === null) return false
    const title =
      why === 'no-exe'
        ? t('mods.summary.no_exe')
        : why === 'running'
          ? t('mods.blocked.running')
          : t('mods.import.wait')
    this.#deps.notify({ tone: 'warn', title, key: KEY })
    return true
  }

  #fail(error: unknown): void {
    this.#deps.notify({ tone: 'error', title: t('mods.import.refused'), body: refusal(error), key: KEY })
  }
}
