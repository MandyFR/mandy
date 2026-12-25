import type { Commands } from '../backend/commands'
import type { CurrentSave, SaveSource } from '../backend/types'
import { messageOf } from '../util'
import { savesSentence } from './savesAnswer'

export interface SavesDeps {
  /** `currentSave` reads Mandy's own save with each search (left out: none is shown). */
  commands: Pick<Commands, 'findSaves' | 'importSaves'> & Partial<Pick<Commands, 'currentSave' | 'usableSaveFolder'>>
  dataDir: () => string
  /** The configured game folder: VODKA keeps its saves in its `data` (empty: not set). */
  gameDir?: () => string
  /** Changes the data folder setting; why not when it is refused, null once it is saved (`SettingsStore.setPath`). */
  setDataDir?: (folder: string) => Promise<string | null>
  /** A game or another run is on: the saves stay as they are. */
  processActive?: () => boolean
}

/** The saves found on this PC (Mandy 1.5, VODKA, older folders, Mandy's own set-aside copies) that Mandy can import. */
export class SavesStore {
  #sources = $state<SaveSource[]>([])
  #current = $state<CurrentSave | null>(null)
  #error = $state<string | null>(null)
  #busy = $state<string | null>(null)
  #results = $state<Record<string, { text: string; failed: boolean }>>({})
  /** The folder the player browsed to: looked in again by every later search. */
  #extra: string | null = null
  /** A search answered since the start. */
  #searched = false
  /** The newest search: an older one's answer is dropped. */
  #request = 0
  readonly #deps: SavesDeps

  constructor(deps: SavesDeps) {
    this.#deps = deps
  }

  /** Mandy's own story save, the one in use, as the last search read it; null before one or when it failed. */
  get current(): CurrentSave | null {
    return this.#current
  }

  get sources(): SaveSource[] {
    return this.#sources
  }

  /** Why the last search failed (the backend's message); null after a good one. */
  get error(): string | null {
    return this.#error
  }

  /** A game or another run is on: nothing is imported, and the data folder is not changed. */
  get locked(): boolean {
    return this.#deps.processActive?.() ?? false
  }

  /** The source being imported or taken as the data folder, or null. */
  get busy(): string | null {
    return this.#busy
  }

  /** What each import answered, in the player's language, by source. */
  get results(): Readonly<Record<string, { text: string; failed: boolean }>> {
    return this.#results
  }

  /** Reads Mandy's own story save alone: quick, where a search goes through the disks. A failure leaves it unknown. */
  async readCurrent(): Promise<void> {
    const dataDir = this.#deps.dataDir()
    const now = dataDir ? await this.#deps.commands.currentSave?.(dataDir).catch(() => null) : null
    if (dataDir === this.#deps.dataDir()) this.#current = now ?? null
  }

  /** What PLAY's line says: Mandy's own save, and with none, whether there are some to import. */
  async look(): Promise<void> {
    await this.readCurrent()
    if (this.#current?.slots === 0 && !this.#searched) await this.find()
  }

  /** Looks for saves on this PC and in `extra` (kept for the next searches); only the newest search counts. */
  async find(extra?: string): Promise<void> {
    if (extra !== undefined) this.#extra = extra
    const request = ++this.#request
    const dataDir = this.#deps.dataDir()
    if (!dataDir) {
      this.#sources = []
      this.#current = null
      this.#error = null
      return
    }
    // Read beside the search; a failure only leaves the line out.
    const current = this.#deps.commands.currentSave?.(dataDir).catch(() => null) ?? Promise.resolve(null)
    try {
      const sources = await this.#deps.commands.findSaves(dataDir, this.#deps.gameDir?.() || null, this.#extra)
      const now = await current
      if (request !== this.#request) return
      this.#sources = sources
      this.#searched = true
      this.#current = now
      this.#error = null
    } catch (error) {
      if (request === this.#request) this.#error = messageOf(error)
    }
  }

  /** Copies a source's saves folder (`savesDir`) into the data folder; never rejects: a refusal is an answer too. */
  async import(source: string): Promise<string> {
    this.#busy = source
    let result: { text: string; failed: boolean }
    try {
      const answer = await this.#deps.commands.importSaves(source, this.#deps.dataDir())
      result = { text: savesSentence(answer), failed: answer.code !== 'imported' }
    } catch (error) {
      result = { text: messageOf(error), failed: true }
    }
    this.#results = { ...this.#results, [source]: result }
    this.#busy = null
    return result.text
  }

  /**
   * "Use this folder": the data folder that holds these saves becomes Mandy's, once the backend said that it can be. Only
   * the setting changes; the folder left is remembered with it and stays in the list. Never rejects: what came of it is
   * in `results`.
   */
  async use(source: string): Promise<void> {
    const { commands, setDataDir, dataDir } = this.#deps
    if (!commands.usableSaveFolder || !setDataDir) return
    this.#busy = source
    let result: { text: string; failed: boolean }
    try {
      const answer = await commands.usableSaveFolder(source, dataDir())
      const usable = answer.code === 'usable' && answer.folder !== null
      const refused = usable ? await setDataDir(answer.folder as string) : null
      result = { text: refused ?? savesSentence(answer), failed: !usable || refused !== null }
    } catch (error) {
      result = { text: messageOf(error), failed: true }
    }
    this.#results = { ...this.#results, [source]: result }
    this.#busy = null
  }
}
