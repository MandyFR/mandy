import type { Commands, Dialogs, Events } from '../backend'
import type { SelfInstallDrive, SelfInstallFallback, SelfInstallStatus, UpdateProgress } from '../backend/types'
import { t } from '../i18n/index.svelte'
import { messageOf } from '../util'
import { releaseError } from './releaseError'
import type { Notify } from './notify'

const INSTALLED: SelfInstallStatus = { state: 'installed', mode: null, defaultDir: '', currentDir: '' }

/** The drive a folder is on (`C:\\…` is on `C:\\`), among the fixed drives. */
function driveOf(dir: string, drives: readonly SelfInstallDrive[]): SelfInstallDrive | null {
  const lower = dir.toLowerCase()
  return drives.find((d) => lower.startsWith(d.root.toLowerCase())) ?? null
}

/**
 * The first start's install (`selfinstall.rs`): a launcher run from where the release was unpacked (or the standalone
 * exe) puts its program in a `Mandy` folder of its own (`C:\\Mandy` by default, or on another drive or in another
 * folder), before anything else is asked. `shown` is the box; Install copies (or downloads) the program there, and the
 * installed launcher starts and this one quits. The saves and the shader cache do not move.
 */
export class SelfInstallStore {
  #commands: Pick<Commands, 'selfInstallTarget' | 'selfInstall' | 'finishSelfInstall'>
  #dialogs: Pick<Dialogs, 'pickFolder'>
  #events: Pick<Events, 'onSelfInstallProgress'>
  #notify: Notify
  #resume: () => void
  readonly status: SelfInstallStatus
  /** Where Install puts Mandy: the default folder, or the one picked. */
  target = $state('')
  /** Free bytes on the target's drive (null: not known). */
  freeBytes = $state<number | null>(null)
  installing = $state(false)
  /** "Later": the box is gone for this session; it comes back at the next start. */
  dismissed = $state(false)
  error = $state<string | null>(null)
  progress = $state<UpdateProgress | null>(null)
  /** The standalone exe's own release was not found: the latest one is being installed instead. */
  fallback = $state<SelfInstallFallback | null>(null)

  constructor(
    deps: {
      commands: Pick<Commands, 'selfInstallTarget' | 'selfInstall' | 'finishSelfInstall'>
      dialogs: Pick<Dialogs, 'pickFolder'>
      events: Pick<Events, 'onSelfInstallProgress'>
      notify: Notify
      /** What the start put off while the box was up (the update check, the runtime packages): run after "Later". */
      resume?: () => void
    },
    status: SelfInstallStatus | undefined,
  ) {
    this.#commands = deps.commands
    this.#dialogs = deps.dialogs
    this.#events = deps.events
    this.#notify = deps.notify
    this.#resume = deps.resume ?? (() => {})
    this.status = status ?? INSTALLED
    this.target = this.status.inPlace ? this.status.currentDir : this.status.defaultDir
    this.freeBytes = driveOf(this.target, this.drives)?.freeBytes ?? null
  }

  /** The fixed drives and their free space. */
  get drives(): readonly SelfInstallDrive[] {
    return this.status.drives ?? []
  }

  /** The drive the target is on, for the quick choices. */
  get drive(): SelfInstallDrive | null {
    return driveOf(this.target, this.drives)
  }

  /** Less free space than the program needs on the target's drive: a warning, Install still works. */
  get lowSpace(): boolean {
    const limit = this.status.lowSpaceBytes ?? 0
    return this.freeBytes !== null && this.freeBytes < limit
  }

  /** The box is on screen (and the shortcuts question waits behind it). */
  get shown(): boolean {
    return !this.dismissed && (this.status.state === 'offer' || this.status.state === 'extractZip')
  }

  /**
   * "Later" is offered beside an unpacked zip (the copy) or an older Mandy: the launcher can go on from there. The
   * standalone exe without leonida.exe has nothing to go on with, so it has Install only.
   */
  get canLater(): boolean {
    return this.status.state === 'offer' && (this.status.mode === 'copy' || !!this.status.older)
  }

  /** The version of the Mandy that Install replaces in the folder this exe was saved in; null when it goes elsewhere. */
  get replaces(): string | null {
    return this.target === this.status.currentDir ? (this.status.older ?? null) : null
  }

  /** "Later": the box goes for this session, the launcher goes on where it is (what the start put off runs now). */
  later(): void {
    if (!this.canLater || this.installing || this.dismissed) return
    this.dismissed = true
    this.#resume()
  }

  /** "Choose another folder…": the folder picker, then the folder the install would really use (or why not). */
  async choose(): Promise<void> {
    if (this.installing) return
    const picked = await this.#dialogs.pickFolder(this.target || undefined, t('selfinstall.pick'))
    if (picked === null) return
    await this.place(picked)
  }

  /** A drive's quick choice: `Mandy` on that drive. */
  async chooseDrive(root: string): Promise<void> {
    if (this.installing) return
    await this.place(root)
  }

  async place(chosen: string): Promise<void> {
    try {
      const target = await this.#commands.selfInstallTarget(chosen)
      this.target = target.dir
      this.freeBytes = target.freeBytes
      this.error = null
    } catch (error) {
      this.error = messageOf(error)
    }
  }

  /** "Install": the launcher copies or downloads itself to `target`, starts from there and quits; a failure stays here. */
  async install(): Promise<void> {
    if (this.installing || this.status.state !== 'offer') return
    this.installing = true
    this.error = null
    this.progress = null
    this.fallback = null
    let off: (() => void) | null = null
    try {
      off = await this.#events.onSelfInstallProgress((p) => {
        if (p.fallback) this.fallback = p.fallback
        else this.progress = p
      })
      await this.#commands.selfInstall(this.target)
    } catch (error) {
      this.error = releaseError(error)
      this.installing = false
      this.progress = null
      this.fallback = null
    } finally {
      off?.()
    }
  }

  /** The start after an install: the old copy is removed; a notice says where Mandy is, or what to delete by hand. */
  async finish(): Promise<void> {
    try {
      const done = await this.#commands.finishSelfInstall()
      if (done === null) return
      if (done.leftover === null) {
        this.#notify({ tone: 'info', title: t('selfinstall.done', { dir: done.installedDir }), key: 'selfinstall' })
      } else {
        this.#notify({
          tone: 'warn',
          title: t('selfinstall.leftover.title'),
          body: t('selfinstall.leftover.body', { path: done.leftover }),
          key: 'selfinstall',
        })
      }
    } catch {
      // Nothing to say: the install itself is done.
    }
  }
}
