import type { Commands, Dialogs, Events } from '../backend'
import type { Config, GivenZip, OlderVersion } from '../backend/types'
import type { FileDrag } from '../backend/window'
import { t } from '../i18n/index.svelte'
import type { Notify } from './notify'
import { releaseError } from './releaseError'

export type GivenZipState =
  | { kind: 'idle' }
  /** A file is held over the window. */
  | { kind: 'over' }
  | { kind: 'looking' }
  /** An older version is being downloaded: so many bytes, of so many when that is known. */
  | { kind: 'fetching'; version: string; bytes: number; total: number | null }
  /** What the file is; the player says whether it goes in. */
  | { kind: 'asked'; zip: GivenZip }
  | { kind: 'installing'; zip: GivenZip }

export interface GivenZipDeps {
  commands: Pick<Commands, 'lookAtZip' | 'installZip' | 'olderVersions' | 'fetchOlder'>
  dialogs: Pick<Dialogs, 'pickFiles'>
  events: Pick<Events, 'onUpdateProgress'>
  config: () => Config
  /** Why nothing can be installed now (a game, the runtimes, an update), in the player's language; null when it can. */
  waits: () => string | null
  /** The files are in, with this leonida.exe, and this launcher goes on (Linux). */
  installed: (leonidaExe: string, version: string) => Promise<void>
  notify: Notify
}

const KEY = 'given-zip'

/**
 * A Mandy zip the player has: dropped on the window, or picked in SETTINGS. It is looked at first (whether it is the
 * official file, its version), and nothing is installed before the player says so.
 */
export class GivenZipStore {
  #state = $state.raw<GivenZipState>({ kind: 'idle' })
  /** The older versions being offered: null while they are looked for; undefined, not offered. */
  #older = $state.raw<readonly OlderVersion[] | null | undefined>(undefined)
  readonly #deps: GivenZipDeps

  constructor(deps: GivenZipDeps) {
    this.#deps = deps
  }

  get state(): GivenZipState {
    return this.#state
  }

  /** A file is being looked at, or its question waits for an answer. */
  get asking(): boolean {
    return this.#state.kind !== 'idle' && this.#state.kind !== 'over'
  }

  drag(drag: FileDrag): void {
    if (this.asking) return
    this.#state = drag.kind === 'over' ? { kind: 'over' } : { kind: 'idle' }
    if (drag.kind === 'drop' && drag.paths.length > 0) void this.look(drag.paths)
  }

  async pick(): Promise<void> {
    if (this.asking) return
    const picked = await this.#deps.dialogs.pickFiles([{ name: 'Mandy', extensions: ['zip'] }])
    if (picked.length > 0) await this.look(picked)
  }

  async look(paths: readonly string[]): Promise<void> {
    if (this.asking) return
    const path = paths.length === 1 ? paths[0]! : null
    if (path === null || !/\.zip$/i.test(path)) {
      this.#fail(t('zip.not_mandy'))
      return
    }
    if (this.#refused()) return
    this.#state = { kind: 'looking' }
    try {
      this.#state = { kind: 'asked', zip: await this.#deps.commands.lookAtZip(path) }
    } catch (error) {
      this.#state = { kind: 'idle' }
      this.#fail(releaseError(error))
    }
  }

  get older(): readonly OlderVersion[] | null | undefined {
    return this.#older
  }

  /** Shows the older versions a site still has, for the player to go back to one. */
  async offerOlder(): Promise<void> {
    if (this.asking || this.#older !== undefined) return
    this.#older = null
    let found: readonly OlderVersion[] = []
    try {
      found = await this.#deps.commands.olderVersions()
    } catch {
      // No site answers: none is online for this player now. Why is in launcher.log, and the check for updates says it.
    }
    // Closed meanwhile: it stays closed.
    if (this.#older === null) this.#older = found
  }

  closeOlder(): void {
    this.#older = undefined
  }

  /** An older version, downloaded and then asked about like a zip the player gave. */
  async goBack(version: string): Promise<void> {
    if (this.asking || this.#refused()) return
    this.closeOlder()
    this.#state = { kind: 'fetching', version, bytes: 0, total: null }
    let unlisten: (() => void) | undefined
    try {
      unlisten = await this.#deps.events.onUpdateProgress(({ stage, bytes, total }) => {
        if (stage === 'downloading' && this.#state.kind === 'fetching') {
          this.#state = { kind: 'fetching', version, bytes, total }
        }
      })
      this.#state = { kind: 'asked', zip: await this.#deps.commands.fetchOlder(version) }
    } catch (error) {
      this.#state = { kind: 'idle' }
      this.#fail(releaseError(error))
    } finally {
      unlisten?.()
    }
  }

  /** After a good start the state stays `installing` where the launcher restarts. On Linux it goes on. */
  async install(): Promise<void> {
    if (this.#state.kind !== 'asked' || this.#state.zip.origin === 'another' || this.#refused()) return
    const { zip } = this.#state
    this.#state = { kind: 'installing', zip }
    try {
      const exe = await this.#deps.commands.installZip(zip.path, this.#deps.config().paths.leonidaExe)
      if (exe === null) return
      await this.#deps.installed(exe, zip.version)
      this.#state = { kind: 'idle' }
    } catch (error) {
      this.#state = { kind: 'idle' }
      this.#fail(releaseError(error))
    }
  }

  close(): void {
    if (this.#state.kind === 'asked') this.#state = { kind: 'idle' }
  }

  #refused(): boolean {
    const why = this.#deps.waits()
    if (why !== null) this.#deps.notify({ tone: 'warn', title: why, key: KEY })
    return why !== null
  }

  #fail(body: string): void {
    this.#deps.notify({ tone: 'error', title: t('zip.failed'), body, key: KEY })
  }
}
