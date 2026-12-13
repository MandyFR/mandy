// The console's lines, its filter and what the screen shows of them.

import type { LogLine, ProcessKind } from '../backend/types'
import { appendCapped, categorize, MAX_LOG_LINES, type ConsoleLine, type LogFilter } from './logBuffer'
import { clock } from '../util'

export class ConsoleStore {
  #lines = $state.raw<ConsoleLine[]>([])
  #nextId = 1
  readonly #now: () => number

  filter = $state<LogFilter>('all')
  /** Keep the view at the newest line. */
  follow = $state(true)

  constructor(now: () => number = Date.now) {
    this.#now = now
  }

  get lines(): ConsoleLine[] {
    return this.#lines
  }

  /** Launcher lines count in `all` only. */
  readonly counts = $derived.by(() => {
    const counts: Record<LogFilter, number> = { all: this.#lines.length, game: 0, shaders: 0, errors: 0 }
    for (const line of this.#lines) {
      if (line.category !== 'launcher') counts[line.category]++
    }
    return counts
  })

  readonly visible = $derived.by(() =>
    this.filter === 'all' ? this.#lines : this.#lines.filter((l) => l.category === this.filter),
  )

  append(lines: LogLine[], kind: ProcessKind | null): void {
    if (lines.length === 0) return
    const at = this.#now()
    const added = lines.map((line): ConsoleLine => ({
      source: line.source,
      text: line.text,
      id: this.#nextId++,
      at,
      category: categorize(line, kind),
    }))
    this.#lines = appendCapped(this.#lines, added, MAX_LOG_LINES)
  }

  clear(): void {
    this.#lines = []
  }

  /** The visible lines as "HH:MM:SS source text", one per line. */
  async copyVisible(): Promise<void> {
    const text = this.visible.map((l) => `${clock(l.at)} ${l.source} ${l.text}`).join('\n')
    await navigator.clipboard.writeText(text)
  }
}
