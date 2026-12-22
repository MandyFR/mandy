import { getContext, setContext } from 'svelte'

/** What the card at the right says of a setting. */
export interface Help {
  title: string
  text: string
  /** What goes with it now: the size the game computes, what is advised for this card. */
  facts: { label: string; value: string }[]
  /** Its default, in words; null for a setting that has none (a folder, a button). */
  byDefault: string | null
  /** Back to the default; null when it is there, or has none. */
  reset: (() => void) | null
}

/** The setting whose help is shown: the last one the pointer rested on, or that took the focus or a press. */
export class HelpTopic {
  #id = $state<string | null>(null)
  #read = $state.raw<(() => Help) | null>(null)

  get id(): string | null {
    return this.#id
  }

  /** Read from the row's own state, so it follows the setting. */
  get current(): Help | null {
    return this.#read?.() ?? null
  }

  select(id: string, read: () => Help): void {
    this.#id = id
    this.#read = read
  }

  /** The rows of the page changed (another tab, a search): the first of the new ones takes its place. */
  clear(): void {
    this.#id = null
    this.#read = null
  }
}

const KEY = Symbol('settings.help')

export function provideHelp(topic: HelpTopic): void {
  setContext(KEY, topic)
}

/** The page's topic; a row used outside the page (a test) gets one nobody shows. */
export function useHelp(): HelpTopic {
  return getContext<HelpTopic | undefined>(KEY) ?? new HelpTopic()
}

/** The pointer passes over other rows on its way to the help card: only a row it rests on becomes the topic. */
export const REST_MS = 130
