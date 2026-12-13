import type { Commands } from '../backend/commands'
import type { SaveSource } from '../backend/types'
import { messageOf } from '../util'

export interface SavesDeps {
  commands: Pick<Commands, 'findSaves' | 'importSaves'>
  dataDir: () => string
  /** The configured game folder: VODKA keeps its saves in its `data` (empty: not set). */
  gameDir?: () => string
}

/** The saves found on this PC (Mandy 1.5, VODKA, older folders, Mandy's own set-aside copies) that Mandy can import. */
export class SavesStore {
  #sources = $state<SaveSource[]>([])
  #error = $state<string | null>(null)
  #busy = $state<string | null>(null)
  #results = $state<Record<string, { text: string; failed: boolean }>>({})
  /** The folder the player browsed to: looked in again by every later search. */
  #extra: string | null = null
  /** The newest search: an older one's answer is dropped. */
  #request = 0
  /** The start's notice asked to bring the import card into view when PC SETUP opens. */
  #reveal = false
  readonly #deps: SavesDeps

  constructor(deps: SavesDeps) {
    this.#deps = deps
  }

  get sources(): SaveSource[] {
    return this.#sources
  }

  /** Why the last search failed (the backend's message); null after a good one. */
  get error(): string | null {
    return this.#error
  }

  /** The source being imported, or null. */
  get busy(): string | null {
    return this.#busy
  }

  /** What each import answered (Rust's text, or its message when it failed), by source. */
  get results(): Readonly<Record<string, { text: string; failed: boolean }>> {
    return this.#results
  }

  /** Asks the import card to come into view the next time it shows (the start's notice opened PC SETUP for it). */
  requestReveal(): void {
    this.#reveal = true
  }

  /** Whether the card was asked to come into view; the ask is used up. */
  takeReveal(): boolean {
    const reveal = this.#reveal
    this.#reveal = false
    return reveal
  }

  /** Looks for saves on this PC and in `extra` (kept for the next searches); only the newest search counts. */
  async find(extra?: string): Promise<void> {
    if (extra !== undefined) this.#extra = extra
    const request = ++this.#request
    const dataDir = this.#deps.dataDir()
    if (!dataDir) {
      this.#sources = []
      this.#error = null
      return
    }
    try {
      const sources = await this.#deps.commands.findSaves(dataDir, this.#deps.gameDir?.() || null, this.#extra)
      if (request !== this.#request) return
      this.#sources = sources
      this.#error = null
    } catch (error) {
      if (request === this.#request) this.#error = messageOf(error)
    }
  }

  /** Copies a source's saves folder (`savesDir`) into the data folder; never rejects: a refusal comes back as its message. */
  async import(source: string): Promise<string> {
    this.#busy = source
    try {
      const text = await this.#deps.commands.importSaves(source, this.#deps.dataDir())
      this.#results = { ...this.#results, [source]: { text, failed: false } }
      return text
    } catch (error) {
      const text = messageOf(error)
      this.#results = { ...this.#results, [source]: { text, failed: true } }
      return text
    } finally {
      this.#busy = null
    }
  }
}
