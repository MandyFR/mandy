/** A value the backend gives on request (and sometimes pushes): null until the first answer. */
export class Loaded<T> {
  #current = $state.raw<T | null>(null)
  #request = 0
  readonly #load: () => Promise<T>

  constructor(load: () => Promise<T>) {
    this.#load = load
  }

  get current(): T | null {
    return this.#current
  }

  /** A value that arrived by itself (an event): it also settles any request still on its way. */
  set(value: T): void {
    this.#request++
    this.#current = value
  }

  /** Asks again; a failure keeps what was there, and an answer that comes after a newer one is dropped. Never rejects. */
  async refresh(): Promise<void> {
    const request = ++this.#request
    try {
      const value = await this.#load()
      if (request === this.#request) this.#current = value
    } catch {
      // The last value stays.
    }
  }
}

/** A yes/no the app sets itself. */
export class Flag {
  #current = $state(false)

  get current(): boolean {
    return this.#current
  }

  set(value: boolean): void {
    this.#current = value
  }
}
