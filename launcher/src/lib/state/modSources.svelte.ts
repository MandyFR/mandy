import type { Commands } from '../backend/commands'
import type { Events } from '../backend/events'
import type { ModOffer, ModProgress, ModSource } from '../backend/types'
import { t } from '../i18n/index.svelte'
import type { ModImportStore } from './modImport.svelte'
import type { ModsStore } from './mods.svelte'
import type { Notify } from './notify'
import { refusal } from './refusal'

export interface ModSourcesDeps {
  commands: Pick<
    Commands,
    | 'modSources'
    | 'addModSource'
    | 'removeModSource'
    | 'modSourceOffers'
    | 'fetchSourceMod'
    | 'forgetSourceMod'
    | 'openSourceModPage'
  >
  events: Pick<Events, 'onModProgress'>
  mods: Pick<ModsStore, 'blocked'>
  modImport: Pick<ModImportStore, 'look' | 'asking'>
  notify: Notify
}

/**
 * The sources of mods the player added. The launcher has none of its own, and asks one only on the player's click: to add
 * it, to see what it offers, or to download from it. What is downloaded is then looked at like any mod the player brings.
 */
export class ModSourcesStore {
  #list = $state.raw<ModSource[]>([])
  /** The source whose mods are shown. */
  #open = $state<string | null>(null)
  #offers = $state.raw<ModOffer[]>([])
  /** Something is asked of a source; one thing at a time. */
  #busy = $state(false)
  /** The mod that is downloaded now. */
  #fetching = $state<string | null>(null)
  #progress = $state.raw<ModProgress | null>(null)
  readonly #deps: ModSourcesDeps

  constructor(deps: ModSourcesDeps) {
    this.#deps = deps
  }

  get list(): ModSource[] {
    return this.#list
  }

  get open(): string | null {
    return this.#open
  }

  get offers(): ModOffer[] {
    return this.#offers
  }

  get busy(): boolean {
    return this.#busy
  }

  get fetching(): string | null {
    return this.#fetching
  }

  get progress(): ModProgress | null {
    return this.#progress
  }

  /** The list alone: no source is asked. */
  async load(): Promise<void> {
    try {
      this.#list = await this.#deps.commands.modSources()
    } catch (error) {
      this.#fail(t('mods.sources.unread'), error)
    }
  }

  /** Adds the source at `address` and shows what it offers; `false` when it could not be read. */
  add(address: string): Promise<boolean> {
    return this.#ask(t('mods.sources.not_added'), async () => {
      const url = await this.#deps.commands.addModSource(address)
      this.#list = await this.#deps.commands.modSources()
      this.#offers = await this.#deps.commands.modSourceOffers(url, false)
      this.#open = url
    })
  }

  /** The mods that came from it stay. */
  remove(source: ModSource): Promise<boolean> {
    return this.#ask(t('mods.sources.unread'), async () => {
      this.#list = await this.#deps.commands.removeModSource(source.url)
      if (this.#open === source.url) this.close()
    })
  }

  show(source: ModSource): Promise<boolean> {
    return this.#ask(t('mods.sources.not_read', { name: source.name }), async () => {
      this.#offers = await this.#deps.commands.modSourceOffers(source.url, true)
      this.#open = source.url
    })
  }

  close(): void {
    this.#open = null
    this.#offers = []
  }

  /** Downloads `offer`, and shows what is in it: it goes in the mods folder only on the player's yes there. */
  async take(offer: ModOffer): Promise<void> {
    const url = this.#open
    if (url === null || this.#deps.mods.blocked !== null || this.#deps.modImport.asking) return
    const { commands, events, modImport } = this.#deps
    await this.#ask(t('mods.sources.not_fetched', { name: offer.title }), async () => {
      this.#fetching = offer.id
      const unlisten = await events.onModProgress((progress) => {
        if (progress.id === offer.id) this.#progress = progress
      })
      try {
        const path = await commands.fetchSourceMod(url, offer.id)
        await modImport.look([path], () => void commands.forgetSourceMod().catch(() => undefined))
      } finally {
        unlisten()
        this.#fetching = null
        this.#progress = null
      }
    })
  }

  async openPage(offer: ModOffer): Promise<void> {
    if (this.#open === null) return
    try {
      await this.#deps.commands.openSourceModPage(this.#open, offer.id)
    } catch (error) {
      this.#fail(t('mods.notice.link_failed'), error)
    }
  }

  async #ask(failure: string, work: () => Promise<void>): Promise<boolean> {
    if (this.#busy) return false
    this.#busy = true
    try {
      await work()
      return true
    } catch (error) {
      this.#fail(failure, error)
      return false
    } finally {
      this.#busy = false
    }
  }

  #fail(title: string, error: unknown): void {
    this.#deps.notify({ tone: 'error', title, body: refusal(error) })
  }
}
