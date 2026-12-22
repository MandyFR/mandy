import type { Commands } from '../backend/commands'
import type { TeamMessage } from '../backend/types'
import type { SettingsStore } from './settings.svelte'

/** How often the message is looked for again while the launcher stays open. */
export const MESSAGE_EVERY_MS = 6 * 60 * 60 * 1000

export interface MessageDeps {
  commands: Pick<Commands, 'teamMessage'>
  settings: Pick<SettingsStore, 'config' | 'markMessageSeen'>
  /** A game or another process runs: nothing is asked meanwhile. */
  processActive: () => boolean
}

/** The version's news let the message go first this long after the start: a slow answer holds them no longer. */
export const MESSAGE_FIRST_MS = 3000

/** The team's message to every player (docs/launcher-message.md): looked for at the start, then rarely; shown once. */
export class MessageStore {
  #message = $state.raw<TeamMessage | null>(null)
  #settled = $state(false)
  #timer: ReturnType<typeof setInterval> | undefined
  readonly #deps: MessageDeps

  constructor(deps: MessageDeps) {
    this.#deps = deps
  }

  /** The message to show: there is one, and the player has not closed it yet. */
  get current(): TeamMessage | null {
    const message = this.#message
    return message && !(this.#deps.settings.config.messagesSeen ?? []).includes(message.id) ? message : null
  }

  /** The first look is over, or took too long: what comes after the message may show. */
  get settled(): boolean {
    return this.#settled
  }

  /** Looks now, and again from time to time. Never rejects: without an answer there is no message. */
  async start(): Promise<void> {
    this.#timer ??= setInterval(() => {
      if (!this.#deps.processActive()) void this.check()
    }, MESSAGE_EVERY_MS)
    const late = setTimeout(() => (this.#settled = true), MESSAGE_FIRST_MS)
    await this.check()
    clearTimeout(late)
    this.#settled = true
  }

  async check(): Promise<void> {
    try {
      this.#message = await this.#deps.commands.teamMessage()
    } catch {
      // Nothing to say, and nobody to say it to.
    }
  }

  /** The player closed it. */
  close(): void {
    if (this.#message) this.#deps.settings.markMessageSeen(this.#message.id)
  }

  destroy(): void {
    clearInterval(this.#timer)
    this.#timer = undefined
  }
}
