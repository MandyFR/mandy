import type { Commands } from '../backend/commands'
import type { Dialogs } from '../backend/dialogs'
import type { Events } from '../backend/events'
import type { Config, Hardware, Package, RuntimeProgress } from '../backend/types'
import { t, tBackend } from '../i18n/index.svelte'
import { autoInstallIds } from '../settings/rules'
import type { Notify } from './notify'
import { messageOf } from '../util'
import { refusal } from './refusal'

export interface RuntimesDeps {
  commands: Pick<Commands, 'runtimeStatus' | 'installRuntimes' | 'importRuntime'> &
    Partial<Pick<Commands, 'removeRuntime'>>
  events: Pick<Events, 'onRuntimeProgress'>
  dialogs: Pick<Dialogs, 'pickFiles' | 'pickFolder'>
  config: () => Config
  /** A game, shader or profile run is active: nothing installs meanwhile. */
  processActive: () => boolean
  notify: Notify
}

const IMPORT_EXTENSIONS = ['dll', 'zip', 'nupkg', 'txt']

/** What an install left undone, in the PC SETUP row's words: the packages still missing, those with other files. */
function leftUndone(packages: Package[]): string {
  const names = (status: Package['status']): string =>
    packages
      .filter((p) => p.status === status)
      .map((p) => tBackend(p.title))
      .join(', ')
  const said: string[] = []
  if (packages.some((p) => p.status === 'Missing')) said.push(t('setup.runtimes.missing', { names: names('Missing') }))
  if (packages.some((p) => p.status === 'Installed')) {
    said.push(t('setup.runtimes.hash_mismatch', { names: names('Installed') }))
  }
  return said.join(' · ')
}

/** The runtime packages beside leonida.exe (DLSS, Streamline, MFG, Agility SDK, SDL, FSR): status, install, import. */
export class RuntimesStore {
  #packages = $state<Package[]>([])
  #progress = $state<RuntimeProgress | null>(null)
  #loading = $state(false)
  #busy = $state(false)
  #checked = $state(false)
  /** A status answer is only taken when no newer request or install has started since. */
  #request = 0
  /** The leonida.exe the packages were read for. */
  #readFor = ''
  /** The leonida.exe whose missing packages were installed by themselves this session (legacy `autoRuntimesTried`). */
  #autoTried = ''
  /** The file dialog of an import is open: a second import opens no second dialog, an install is ignored. */
  #picking = false
  /** The card of an auto-install an import's open dialog put off (undefined: none): tried again once the import is over. */
  #autoPutOff: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null | undefined = undefined
  readonly #deps: RuntimesDeps

  constructor(deps: RuntimesDeps) {
    this.#deps = deps
  }

  get packages(): Package[] {
    return this.#packages
  }

  /** The folder the packages lie in: leonida.exe's, unless the backend says another. */
  get root(): string {
    const told = this.#packages.find((p) => p.root)?.root
    return told ?? this.#deps.config().paths.leonidaExe.replace(/[\\/][^\\/]+$/, '')
  }

  /** The install or import in progress (the backend's events); null when none is. */
  get progress(): RuntimeProgress | null {
    return this.#progress
  }

  /** An install or import is running. */
  get busy(): boolean {
    return this.#busy
  }

  get loading(): boolean {
    return this.#loading
  }

  /** The status was read at least once. */
  get checked(): boolean {
    return this.#checked
  }

  /** Reads the packages again; a failure raises an error notice and keeps the last answer. */
  async refresh(): Promise<void> {
    const request = ++this.#request
    const leonidaExe = this.#deps.config().paths.leonidaExe
    if (!leonidaExe) return
    this.#loading = true
    try {
      const next = await this.#deps.commands.runtimeStatus(leonidaExe)
      if (request === this.#request) {
        this.#packages = next
        this.#checked = true
        this.#readFor = leonidaExe
      }
    } catch (error) {
      if (request === this.#request) {
        this.#deps.notify({ tone: 'error', title: t('runtimes.notice.status_failed'), body: messageOf(error) })
      }
    } finally {
      if (request === this.#request) this.#loading = false
    }
  }

  /** `id` null installs every package. */
  async install(id: string | null): Promise<void> {
    await this.#run(
      async (leonidaExe) => {
        this.#progress = { id: id ?? '', message: t('runtimes.progress.preparing'), bytes: 0, total: null }
        this.#packages = await this.#deps.commands.installRuntimes(leonidaExe, id)
      },
      { done: 'runtimes.notice.installed', failed: 'runtimes.notice.install_failed' },
    )
  }

  /**
   * Installs the packages one after the other (the first failure stops the rest). The backend also answers an id it had
   * nothing to do for: a package still not verified at the end makes it a failure that names what is left.
   */
  async installMany(ids: string[]): Promise<void> {
    if (ids.length === 0) return
    await this.#run(
      async (leonidaExe) => {
        for (const id of ids) {
          this.#progress = { id, message: t('runtimes.progress.installing', { id }), bytes: 0, total: null }
          this.#packages = await this.#deps.commands.installRuntimes(leonidaExe, id)
        }
        const left = this.#packages.filter((p) => ids.includes(p.id) && p.status !== 'Verified')
        if (left.length > 0) throw new Error(leftUndone(left))
      },
      { done: 'runtimes.notice.all_installed', failed: 'runtimes.notice.install_failed' },
    )
  }

  /**
   * Legacy `autoInstallRuntimes`: once a session for each leonida.exe, after its packages were read, the missing ones
   * this card can use (`autoInstallIds`) install themselves, with the progress and the notices of Install. Nothing
   * happens (and the next call tries again) while the packages read are another exe's, or while a run, another
   * install or an import's file dialog is on; one put off by that dialog is tried again once the dialog is closed (after
   * the import of the files chosen, if any). A failure is the install's error notice; the package stays for Install by hand.
   */
  async autoInstall(hardware: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null): Promise<void> {
    const leonidaExe = this.#deps.config().paths.leonidaExe
    if (!leonidaExe || this.#readFor !== leonidaExe || this.#autoTried === leonidaExe) return
    if (this.#picking) {
      this.#autoPutOff = hardware
      return
    }
    if (this.#busy || this.#deps.processActive()) return
    this.#autoTried = leonidaExe
    await this.installMany(autoInstallIds(this.#packages, hardware))
  }

  /** Removes a package installed only on request (NVIDIA's DLSS 5 DLL): its files, and its folder when left empty. */
  async remove(id: string): Promise<void> {
    const removeRuntime = this.#deps.commands.removeRuntime
    if (!removeRuntime) return
    await this.#run(
      async (leonidaExe) => {
        this.#packages = await removeRuntime(leonidaExe, id)
      },
      { done: 'runtimes.notice.removed', failed: 'runtimes.notice.remove_failed' },
    )
  }

  /** Asks for the files of a package (a DLL, a zip or a nupkg), then has the backend verify and copy them. */
  async importFiles(id: string): Promise<void> {
    if (this.#busy || this.#picking || this.#deps.processActive() || !this.#deps.config().paths.leonidaExe) return
    await this.#pickAndImport(id)
    const putOff = this.#autoPutOff
    this.#autoPutOff = undefined
    if (putOff !== undefined) await this.autoInstall(putOff)
  }

  async #pickAndImport(id: string): Promise<void> {
    let files: string[]
    this.#picking = true
    try {
      files = await this.#deps.dialogs.pickFiles([{ name: t('runtimes.import.filter'), extensions: IMPORT_EXTENSIONS }])
    } catch (error) {
      this.#deps.notify({ tone: 'error', title: t('runtimes.notice.import_failed'), body: messageOf(error) })
      return
    } finally {
      this.#picking = false
    }
    if (files.length === 0) return
    await this.#run(
      async (leonidaExe) => {
        this.#progress = { id, message: t('runtimes.progress.preparing'), bytes: 0, total: null }
        this.#packages = await this.#deps.commands.importRuntime(leonidaExe, id, files)
      },
      { done: 'runtimes.notice.imported', failed: 'runtimes.notice.import_failed' },
    )
  }

  /**
   * Shows the runtime folder in a folder dialog: the package's own folder when it is installed, else the folder of
   * leonida.exe. A dialog that fails is tried once more at the root; a second failure raises an error notice.
   */
  async openFolder(id: string): Promise<void> {
    const root = this.root
    if (!root) return
    const found = this.#packages.find((p) => p.id === id)
    const sep = root.startsWith('/') ? '/' : '\\'
    const target = found && found.status !== 'Missing' && found.folder ? `${root}${sep}${found.folder}` : root
    const title = found
      ? t('runtimes.folder.package_title', { name: tBackend(found.title), folder: target })
      : t('runtimes.folder.title', { folder: root })
    try {
      await this.#deps.dialogs.pickFolder(target, title)
    } catch {
      try {
        await this.#deps.dialogs.pickFolder(root, t('runtimes.folder.title', { folder: root }))
      } catch (error) {
        this.#deps.notify({ tone: 'error', title: t('runtimes.notice.folder_failed'), body: messageOf(error) })
      }
    }
  }

  async #run(
    work: (leonidaExe: string) => Promise<void>,
    notices: {
      done:
        | 'runtimes.notice.installed'
        | 'runtimes.notice.all_installed'
        | 'runtimes.notice.imported'
        | 'runtimes.notice.removed'
      failed: 'runtimes.notice.install_failed' | 'runtimes.notice.import_failed' | 'runtimes.notice.remove_failed'
    },
  ): Promise<void> {
    const leonidaExe = this.#deps.config().paths.leonidaExe
    if (this.#busy || this.#picking || this.#deps.processActive() || !leonidaExe) return
    this.#busy = true
    this.#request++
    this.#loading = false
    let unlisten: (() => void) | undefined
    let failed = false
    try {
      unlisten = await this.#deps.events.onRuntimeProgress((progress) => {
        if (this.#busy) this.#progress = progress
      })
      await work(leonidaExe)
      this.#checked = true
      this.#deps.notify({ tone: 'info', title: t(notices.done) })
    } catch (error) {
      failed = true
      this.#deps.notify({ tone: 'error', title: t(notices.failed), body: refusal(error) })
    } finally {
      unlisten?.()
      this.#busy = false
      this.#progress = null
    }
    if (failed) await this.refresh()
  }
}
