import { messageOf } from '../util'

export type MetalState =
  | { kind: 'idle' }
  /** It is fetched from where Mandy's team keeps it, as Apple's licence lets them. */
  | { kind: 'fetching' }
  /** `why`: what was wrong with the last file. */
  | { kind: 'asked'; why: string | null }
  /** Apple's page is open: the image is taken once it is among the downloads. */
  | { kind: 'waiting' }
  | { kind: 'putting' }

/** Between two looks among the player's downloads, in milliseconds. */
export const LOOKS_EVERY = 3000

export interface MetalDeps {
  /** Fetches D3DMetal and puts it in place; refused where nobody has it, or nobody answers. */
  fetch: () => Promise<void>
  /** Apple's image among the downloads, once all of it is there. */
  image: () => Promise<string | null>
  /** Takes D3DMetal out of it. */
  take: (image: string) => Promise<void>
  /** Opens Apple's page. */
  open: () => Promise<void>
  /** The player names the file. */
  pick: () => Promise<string | null>
}

/** A Mac's first start wants Apple's D3DMetal. Mandy fetches it; where that fails the player gets it from Apple, with an Apple account, and Mandy takes it from the downloads. */
export class MetalStore {
  #state = $state.raw<MetalState>({ kind: 'idle' })
  #play: () => void = () => {}
  #timer: ReturnType<typeof setTimeout> | undefined
  /** Those that would not do. */
  readonly #refused: string[] = []
  readonly #deps: MetalDeps

  constructor(deps: MetalDeps) {
    this.#deps = deps
  }

  get state(): MetalState {
    return this.#state
  }

  /** `play` goes on with the start once it is there. */
  async ask(play: () => void): Promise<void> {
    this.#play = play
    this.#state = { kind: 'fetching' }
    try {
      await this.#deps.fetch()
    } catch {
      this.#state = { kind: 'asked', why: null }
      return
    }
    this.#state = { kind: 'idle' }
    this.#play()
  }

  /** Takes the one that is there already, else opens Apple's page and waits for it. */
  async get(): Promise<void> {
    if (await this.#look()) return
    if (this.#state.kind !== 'asked' && this.#state.kind !== 'waiting') return
    this.#state = { kind: 'waiting' }
    this.#wait()
    try {
      await this.#deps.open()
    } catch (error) {
      this.#stop({ kind: 'asked', why: messageOf(error) })
    }
  }

  async choose(): Promise<void> {
    const file = await this.#deps.pick()
    if (file && (this.#state.kind === 'asked' || this.#state.kind === 'waiting')) await this.#take(file)
  }

  close(): void {
    if (this.#state.kind !== 'putting' && this.#state.kind !== 'fetching') this.#stop({ kind: 'idle' })
  }

  #stop(state: MetalState): void {
    clearTimeout(this.#timer)
    this.#state = state
  }

  #wait(): void {
    clearTimeout(this.#timer)
    this.#timer = setTimeout(() => {
      void this.#look().then((found) => {
        if (!found && this.#state.kind === 'waiting') this.#wait()
      })
    }, LOOKS_EVERY)
  }

  /** Whether one was there, whatever became of it. */
  async #look(): Promise<boolean> {
    const image = await this.#deps.image().catch(() => null)
    if (!image || this.#refused.includes(image)) return false
    if (this.#state.kind !== 'asked' && this.#state.kind !== 'waiting') return true
    await this.#take(image)
    return true
  }

  async #take(image: string): Promise<void> {
    this.#stop({ kind: 'putting' })
    try {
      await this.#deps.take(image)
    } catch (error) {
      this.#refused.push(image)
      this.#state = { kind: 'asked', why: messageOf(error) }
      return
    }
    this.#state = { kind: 'idle' }
    this.#play()
  }
}
