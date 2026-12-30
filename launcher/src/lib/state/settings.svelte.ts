import type { Commands } from '../backend/commands'
import type { Bootstrap, Config, Definition, Hardware, LaunchOptions, Paths, Values } from '../backend/types'
import { i18n, pickLanguage, t, type Lang } from '../i18n/index.svelte'
import { SETTINGS_LAYOUT, unplacedDefinitions, type SettingsTabId } from '../settings/layout'
import { DLSS_PRESET, PICTURE_PRESET, PS5_PRO, ps5ProWrites } from '../settings/profile'
import {
  CONSOLE,
  BESIDE_KEYS,
  PROFILE_KEYS,
  RAY_TRACING,
  activeProfile,
  profileSettings,
  profileWrites,
  type ProfileId,
} from '../settings/profiles'
import { MENU_PREFIX, applyMfgDefault, mfgUnlockerMenuWrite, mfgUnlockerWrites, settingValue } from '../settings/rules'
import { tabModifiedCount } from './settingsView'
import { CHECKED_AT_START } from './setupRules'
import { THEME_PRESET, themeFromPreset, type ThemeId } from './theme'
import { messageOf, onMac } from '../util'

/** settings.ini's key of the output size, the launch option `resolution` (`#followFile`). */
const RESOLUTION = 'resolution'
/** On a Mac: the console chosen in F1 for the next start (`settings.rs`, `CONSOLE`). */
const F1_CONSOLE = MENU_PREFIX + 'console'

/** The ids of closed messages that are kept: the team's file holds one message at a time. */
const MESSAGES_KEPT = 50

/** Settings changed together by one click, with what they were: "Undo" puts them back. */
interface Change {
  /** What asked for it: a profile, or the video memory card's advice. */
  by: 'profile' | 'memory'
  before: Values
  after: Values
  /** The parts of the configuration that went with them. */
  ps5ProReplaced: Config['ps5ProReplaced']
  ownSettings: Config['ownSettings']
}

/** What every option was before a reset of all of them: "Undo the reset" puts it back. */
interface Reset {
  before: { values: Values; launch: LaunchOptions }
  ps5ProReplaced: Config['ps5ProReplaced']
}

/** Title settings changed within this time are written together. */
export const SETTING_WRITE_DELAY_MS = 300

/** The record without `key` (the same object when it has none). */
function without<K extends string>(errors: Partial<Record<K, string>>, key: K): Partial<Record<K, string>> {
  if (!(key in errors)) return errors
  const rest = { ...errors }
  delete rest[key]
  return rest
}

type SettingsCommands = Pick<Commands, 'saveConfig' | 'loadSettings' | 'saveSettings' | 'checkPath'> &
  Partial<Pick<Commands, 'findGame' | 'gameNear'>>

/** In the player's own settings kept aside: the data folder they are of. */
const KEPT_IN = 'data_dir'

/**
 * The launcher's configuration (config.json), the game's settings (settings.ini) and the theme and language the window
 * shows. Writes are promise chains, so two are never in flight together and they land in the order they were made.
 */
export class SettingsStore {
  readonly #definitions: Definition[]
  readonly #nativeDefinitions: Definition[]
  readonly #commands: SettingsCommands
  readonly #onGameNear: ((folder: string) => void) | undefined
  readonly #defaultLaunch: LaunchOptions

  #config = $state<Config>() as Config
  /** settings.ini as the backend last gave it. */
  #loaded = $state<Values>({})
  /** Changes not written yet (the 300 ms batch). */
  #pending = $state<Values>({})
  #busy = $state(0)
  /** Writes (config.json and settings.ini) that finished without error since the store was made. */
  #saves = $state(0)
  /** One error per write queue: a write that works in one must not hide the failure of the other. */
  #configError = $state<string | null>(null)
  #valuesError = $state<string | null>(null)
  /** Why the last read of settings.ini failed: kept apart, so a read that works clears it and not a write's error. */
  #readError = $state<string | null>(null)
  /**
   * What the backend said about an edit it refused (setPath), by path key: the saved path is unchanged, so this only
   * shows on its row. A path accepted later removes it.
   */
  #editErrors = $state<Partial<Record<keyof Paths, string>>>({})
  /**
   * What the backend said about a saved path it refused at start (checkSavedPaths): that path is the one in use, so it
   * locks PLAY until a good one is saved.
   */
  #savedErrors = $state<Partial<Record<keyof Paths, string>>>({})

  #timer: ReturnType<typeof setTimeout> | undefined
  #configQueue: Promise<void> = Promise.resolve()
  #settingsQueue: Promise<void> = Promise.resolve()
  /** Writes of settings.ini started and not finished. */
  #valueWrites = 0
  #loadRequest = 0
  /** The newest `loadValues` read (it never rejects). */
  #lastRead: Promise<void> = Promise.resolve()
  /** Whether what `values` says is what the file has: a read has worked, and none failed since. */
  #hasRead = false
  #findingGame = $state(false)
  /** `setPath` calls not finished (the check, then the save): `flush` waits for them. */
  #pathChanges: readonly Promise<string | null>[] = []
  /** MFG Unlocker switches whose settings.ini write has not answered yet (they answer in order). */
  #mfgWrites = 0
  /** The newest MFG Unlocker switch: only its refusal puts the option back. */
  #mfgSwitch = 0
  /** What a refused switch puts the option back to: its value before the oldest switch settings.ini has not agreed with. */
  #mfgAgreed = false
  /** The last change made of several settings together (a profile, the memory card's advice). */
  #change = $state<Change | null>(null)
  /** The last reset of every option (`resetAll`). */
  #reset = $state<Reset | null>(null)

  /** `onGameNear`: the game was in another folder than the one chosen, and that one was taken. */
  constructor(deps: { commands: SettingsCommands; onGameNear?: (folder: string) => void }, boot: Bootstrap) {
    this.#commands = deps.commands
    this.#onGameNear = deps.onGameNear
    const config = structuredClone(boot.config)
    // A launch option the stored config does not have yet (saved by an older launcher) reads as its default.
    config.launch = { ...structuredClone(boot.defaultLaunch), ...config.launch }
    // A config saved before the shortcuts question existed has not asked it yet.
    config.shortcutsAsked = config.shortcutsAsked === true
    this.#config = config
    this.#defaultLaunch = structuredClone(boot.defaultLaunch)
    this.#definitions = boot.definitions
    this.#nativeDefinitions = boot.definitions.map((d) =>
      d.nativeDefault ? { ...d, defaultDetail: d.nativeDefault } : d,
    )
  }

  /** The game's settings, with the defaults of the engine chosen. */
  get definitions(): Definition[] {
    return this.#config.launch.engine === 'native' ? this.#nativeDefinitions : this.#definitions
  }

  get config(): Config {
    return this.#config
  }

  /** The game's settings as they show: the file's values with the changes not written yet. An absent key is `default`. */
  get values(): Values {
    const merged: Values = { ...this.#loaded }
    for (const [key, value] of Object.entries(this.#pending)) {
      if (value === 'default') delete merged[key]
      else merged[key] = value
    }
    return merged
  }

  /** The launch options as the launcher starts them: what a row compares with to show it is changed. */
  get defaultLaunch(): LaunchOptions {
    return this.#defaultLaunch
  }

  get theme(): ThemeId {
    return themeFromPreset(this.#config.theme.preset)
  }

  /**
   * The backend's message for each path it refused, until a good one replaces it: a refused edit, else the saved path
   * refused at start. What the rows and the first run show.
   */
  get pathErrors(): Partial<Record<keyof Paths, string>> {
    return { ...this.#savedErrors, ...this.#editErrors }
  }

  /** The saved paths the backend refused at start (first-run blockers); a refused edit is not one. */
  get savedPathErrors(): Partial<Record<keyof Paths, string>> {
    return this.#savedErrors
  }

  /** A write is in progress. */
  get saving(): boolean {
    return this.#busy > 0
  }

  /** How many writes finished without error: a page shows "Saved" when this goes up and `error` is null. */
  get saves(): number {
    return this.#saves
  }

  /**
   * The text of the last write or read that failed (config.json first); null once the queue that failed wrote again (a
   * read's error also goes when a read works).
   */
  get error(): string | null {
    return this.#configError ?? this.#valuesError ?? this.#readError
  }

  /**
   * Reads settings.ini again. A change made since the request started wins over the answer. When a newer read takes
   * over (a data folder change starts one), this resolves only once that one has answered: what a caller wants after
   * `await loadValues()` is `values` as they will stay.
   */
  async loadValues(): Promise<void> {
    const dataDir = this.#config.paths.dataDir
    if (!dataDir) return
    const request = ++this.#loadRequest
    const read = (async () => {
      try {
        const snapshot = await this.#commands.loadSettings(dataDir)
        if (request !== this.#loadRequest || this.#valueWrites > 0) return
        this.#loaded = snapshot
        this.#hasRead = true
        this.#readError = null
        this.#followFile()
      } catch (error) {
        if (request !== this.#loadRequest) return
        this.#hasRead = false
        this.#readError = messageOf(error)
      }
    })()
    this.#lastRead = read
    await this.#readsEnd()
  }

  /** Every read is through, those that began while an earlier one was waited for too. */
  async #readsEnd(): Promise<void> {
    let waited: Promise<void> | undefined
    while (this.#lastRead !== waited) {
      waited = this.#lastRead
      await waited
    }
  }

  /**
   * A launch option: saved with config.json. The resolution is written into settings.ini too, where the game's F1 menu
   * keeps it (`#followFile`). A console chosen is that console alone: the PS5 Pro preset goes, with what it set.
   */
  setLaunch<K extends keyof LaunchOptions>(key: K, value: LaunchOptions[K]): void {
    this.#config.launch[key] = value
    if (key === 'console') this.#undoPs5Pro()
    void this.#saveConfig()
    if (key === 'resolution') this.setValue(RESOLUTION, String(value))
    if (key === 'console' && onMac()) this.setValue(F1_CONSOLE, String(value))
    if (key === 'console' && PICTURE_PRESET in this.values) this.setValue(PICTURE_PRESET, 'default')
  }

  /**
   * The "Graphics preset" row: a console, or PS5 Pro, the Series X with the game's picture preset on (`graphicsPreset`).
   * PS5 Pro also sets the upscaler, frame generation, Reflex and the frame-rate cap (`ps5ProWrites`), where the player sees
   * them and may change them; a console chosen again puts back what they were, save what was changed since.
   */
  setGraphicsPreset(preset: string, hardware?: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null): void {
    this.setLaunch('console', preset === PS5_PRO ? 'series-x' : preset)
    if (preset !== PS5_PRO) return
    this.setValue(PICTURE_PRESET, PS5_PRO)
    const replaced: { before: Values; wrote: Values } = { before: {}, wrote: {} }
    for (const [key, value] of Object.entries(ps5ProWrites(hardware))) {
      const before = this.#ps5ProValue(key)
      if (before === value) continue
      replaced.before[key] = before
      replaced.wrote[key] = value
      this.#setPs5ProValue(key, value)
    }
    this.#config.ps5ProReplaced = replaced
    void this.#saveConfig()
  }

  /** A setting a profile or the memory card changes: the console is the launch option, the others settings.ini's. */
  #valueOf(key: string): string {
    return key === CONSOLE ? this.#config.launch.console : settingValue(this.values, key)
  }

  /** Writes settings that go together. The caller saves the configuration. */
  #writeTogether(writes: Values): void {
    for (const [key, value] of Object.entries(writes)) {
      if (this.#valueOf(key) === value) continue
      if (key === CONSOLE) this.#config.launch.console = value
      else this.setValue(key, value)
      if (key === RESOLUTION) this.#config.launch.resolution = value
    }
  }

  /** Changes settings together for `by`, keeping what they were for "Undo". */
  #changeTogether(by: Change['by'], writes: Values): void {
    this.#change = {
      by,
      before: Object.fromEntries(Object.keys(writes).map((key) => [key, this.#valueOf(key)])),
      after: { ...writes },
      ps5ProReplaced: $state.snapshot(this.#config.ps5ProReplaced),
      ownSettings: $state.snapshot(this.#config.ownSettings),
    }
    this.#writeTogether(writes)
    // What PS5 Pro had set beside the picture (frame generation, Reflex...) is the player's from here on: a console
    // chosen later must not put back what was there before all this.
    if (CONSOLE in writes) this.#config.ps5ProReplaced = null
  }

  /** The profile the settings are now; null for the player's own. */
  profile(hardware: Hardware | null): ProfileId | null {
    return activeProfile(this.#config.launch, this.values, hardware, this.definitions)
  }

  /**
   * A profile of the SETTINGS page: its settings (`PROFILE_KEYS`) and nothing else, but for what the advice for this PC
   * sets `beside` it. The player's own are kept aside first, when that is what is set now, and stay as they were from
   * one profile to the next; "Custom" puts them back.
   */
  applyProfile(id: ProfileId, hardware: Hardware | null, beside: Values = {}): void {
    const now = this.profile(hardware)
    const more = Object.fromEntries(Object.entries(beside).filter(([key, value]) => this.#valueOf(key) !== value))
    if (now === id && Object.keys(more).length === 0) return
    const valuesOf = (keys: readonly string[]): Values =>
      Object.fromEntries(keys.map((key) => [key, this.#valueOf(key)]))
    const before = valuesOf(Object.keys(more))
    const kept = this.ownSettings
    const own =
      now === null
        ? { ...valuesOf(PROFILE_KEYS), ...before, [KEPT_IN]: this.#config.paths.dataDir }
        : kept && { ...before, ...kept }
    const writes = profileWrites(profileSettings(id, hardware, this.definitions), this.values)
    this.#changeTogether('profile', { ...writes, ...more })
    this.#config.ownSettings = own
    void this.#saveConfig()
  }

  /** The player's own settings, kept aside while a profile is on: those of this data folder, whose settings.ini it is. */
  get ownSettings(): Values | null {
    const own = this.#config.ownSettings
    return own && (own[KEPT_IN] ?? this.#config.paths.dataDir) === this.#config.paths.dataDir ? own : null
  }

  /** "Custom" can put the player's own settings back. */
  get hasOwnSettings(): boolean {
    return this.ownSettings !== null
  }

  /** "Custom": the player's own settings back as they were before a profile replaced them. */
  restoreOwnSettings(): void {
    const own = this.ownSettings
    if (!own) return
    // Only what a profile sets, and only values the settings take: the file may have been edited by hand.
    const writes = [...PROFILE_KEYS, ...BESIDE_KEYS]
      .filter((key) => {
        const value = own[key]
        if (value === undefined) return false
        if (key === CONSOLE) return value === 'series-s' || value === 'series-x'
        if (key === RAY_TRACING) return value === 'default' || value === '0' || value === '1'
        if (key === RESOLUTION) return value === 'default' || /^\d+x\d+$/.test(value)
        return value === 'default' || !!this.definitions.find((d) => d.key === key)?.choices.includes(value)
      })
      .map((key) => [key, own[key] ?? 'default'])
    this.#changeTogether('profile', Object.fromEntries(writes) as Values)
    void this.#saveConfig()
  }

  /** What the video memory card advises, at the player's click. */
  applyMemoryFix(writes: Values): void {
    this.#changeTogether('memory', writes)
    void this.#saveConfig()
  }

  /** What "Undo" would take back: the last change made together, while its settings are still as it left them. */
  get undoable(): Change['by'] | null {
    const change = this.#change
    if (!change || !Object.entries(change.after).every(([key, value]) => this.#valueOf(key) === value)) return null
    return change.by
  }

  /** Puts the settings of the last change made together back as they were. */
  undoChange(): void {
    const change = this.#change
    if (!change || this.undoable === null) return
    this.#change = null
    this.#writeTogether(change.before)
    this.#config.ps5ProReplaced = change.ps5ProReplaced
    this.#config.ownSettings = change.ownSettings
    void this.#saveConfig()
  }

  #ps5ProValue(key: string): string {
    return key === DLSS_PRESET ? this.#config.launch.dlssPreset : settingValue(this.values, key)
  }

  /** (A launch option is saved by the caller.) */
  #setPs5ProValue(key: string, value: string): void {
    if (key === DLSS_PRESET) this.#config.launch.dlssPreset = value
    else this.setValue(key, value)
  }

  /** Puts back what PS5 Pro replaced, save what is no longer as it wrote it. The caller saves the config. */
  #undoPs5Pro(): void {
    const replaced = this.#config.ps5ProReplaced
    if (!replaced) return
    this.#config.ps5ProReplaced = null
    for (const [key, value] of Object.entries(replaced.wrote)) {
      if (this.#ps5ProValue(key) === value) this.#setPs5ProValue(key, replaced.before[key] ?? 'default')
    }
  }

  /**
   * settings.ini's `resolution` is the one place the output size is kept: the game's F1 menu writes it while the game
   * runs, PLAY no longer passes the launcher's own over it (process.rs `launch_resolution`), and the launch option
   * follows the file (a written `default` too) whenever it is read. A file without the line leaves the option as it is
   * (PLAY writes it there); a change of the row not written yet wins.
   */
  #followFile(): void {
    this.#followConsole()
    const written = this.#loaded[RESOLUTION]
    if (written === undefined || RESOLUTION in this.#pending || written === this.#config.launch.resolution) return
    this.#config.launch.resolution = written
    void this.#saveConfig()
  }

  /** The same for the console on a Mac, whose engine is told it by PLAY alone: what F1 was told last is the launcher's too. */
  #followConsole(): void {
    const written = this.#loaded[F1_CONSOLE]
    if (!onMac() || written === undefined || F1_CONSOLE in this.#pending || written === this.#config.launch.console)
      return
    this.#config.launch.console = written
    void this.#saveConfig()
  }

  /**
   * A path (or the custom MFG Unlocker DLL, a launch option checked as one): the backend checks it first. The error text
   * comes back and nothing changes when it is refused; null when it is kept. A game folder without the game in it gives
   * way to the one with the whole game near it, if there is one.
   */
  async setPath(key: keyof Paths | 'mfgUnlocker', value: string): Promise<string | null> {
    const change = this.#setPath(key, value)
    this.#pathChanges = [...this.#pathChanges, change]
    try {
      return await change
    } finally {
      this.#pathChanges = this.#pathChanges.filter((other) => other !== change)
    }
  }

  async #setPath(key: keyof Paths | 'mfgUnlocker', value: string): Promise<string | null> {
    const previous = key === 'mfgUnlocker' ? this.#config.launch.mfgUnlocker : this.#config.paths[key]
    // The same path is asked about again only while it stands refused: it may have been fixed on disk since.
    const refused = key !== 'mfgUnlocker' && (key in this.#editErrors || key in this.#savedErrors)
    if (value === previous && !refused) return null
    const near = key === 'gameDir' ? await this.#gameNear(value) : null
    if (near !== null) value = near
    try {
      await this.#commands.checkPath(key, value)
    } catch (error) {
      const message = messageOf(error)
      // The saved path is unchanged: the refusal shows on its row and locks nothing.
      if (key !== 'mfgUnlocker') this.#editErrors = { ...this.#editErrors, [key]: message }
      return message
    }
    if (key !== 'mfgUnlocker') {
      this.#editErrors = without(this.#editErrors, key)
      this.#savedErrors = without(this.#savedErrors, key)
    }
    // What waits is written to the folder it was made for.
    if (key === 'dataDir') await this.#writeValues()
    if (key === 'mfgUnlocker') this.#config.launch.mfgUnlocker = value
    else this.#config.paths[key] = value
    await this.#saveConfig()
    if (key === 'dataDir') {
      this.#loadRequest++
      this.#loaded = {}
      // "Undo" is about the settings of the folder before.
      this.#change = null
      this.#reset = null
      await this.loadValues()
    }
    if (near !== null) this.#onGameNear?.(near)
    return null
  }

  /** Where the whole game is, when it is near `folder` and not in it. */
  async #gameNear(folder: string): Promise<string | null> {
    try {
      return (await this.#commands.gameNear?.($state.snapshot(this.#config), folder)) ?? null
    } catch {
      // The folder is then refused for what it is.
      return null
    }
  }

  /** The game is being looked for on this PC's drives. */
  get findingGame(): boolean {
    return this.#findingGame
  }

  /**
   * Looks for the game on the drives when no folder with the whole of it is known, which can take seconds, and takes the
   * folder found, with what is in it. Not over a folder chosen meanwhile, nor while `busy` (a game runs with the paths
   * there are). True when a folder was taken in the place of another.
   */
  async findGame(busy: () => boolean = () => false): Promise<boolean> {
    if (!this.#commands.findGame || this.#findingGame) return false
    const asked = $state.snapshot(this.#config)
    this.#findingGame = true
    try {
      const found = await this.#commands.findGame(asked)
      if (!found) return false
      const before = asked.paths
      for (const key of ['leonidaExe', 'dataDir', 'gameDir'] as const) {
        if (busy() || this.#config.paths.gameDir !== before.gameDir) return false
        if (found[key] !== before[key] && this.#config.paths[key] === before[key]) await this.setPath(key, found[key])
      }
      return before.gameDir !== '' && this.#config.paths.gameDir !== before.gameDir
    } finally {
      this.#findingGame = false
    }
  }

  /**
   * Asks the backend about the saved game folder, leonida.exe, data and cache folders (legacy `refreshReady` at start):
   * one it refuses (moved, deleted or made read-only since the last start) keeps its message in `savedPathErrors`,
   * which makes it a first-run blocker. An empty path is not asked about; a path changed while it was checked keeps the
   * newer answer.
   */
  async checkSavedPaths(): Promise<void> {
    await Promise.all(
      CHECKED_AT_START.map(async (key) => {
        const value = this.#config.paths[key]
        if (value.trim() === '') return
        try {
          await this.#commands.checkPath(key, value)
        } catch (error) {
          if (this.#config.paths[key] === value) this.#savedErrors = { ...this.#savedErrors, [key]: messageOf(error) }
        }
      }),
    )
  }

  /** A title setting (settings.ini): shown at once, written with the others changed within 300 ms. */
  setValue(key: string, value: string): void {
    this.#pending = { ...this.#pending, [key]: value }
    clearTimeout(this.#timer)
    this.#timer = setTimeout(() => void this.#writeValues(), SETTING_WRITE_DELAY_MS)
  }

  /**
   * The launcher's theme. The colours an older launcher's palette editor saved go: nothing reads them any more.
   */
  setTheme(id: ThemeId): void {
    this.#config.theme = { preset: THEME_PRESET[id], colors: {} }
    void this.#saveConfig()
  }

  /** The first start's shortcuts question was answered (Yes or No): saved with config.json, it is not asked again. */
  markShortcutsAsked(): void {
    if (this.#config.shortcutsAsked) return
    this.#config.shortcutsAsked = true
    void this.#saveConfig()
  }

  /** The notice that HDR is off now was closed or used: it is not shown again. */
  markHdrSaid(): void {
    if (!this.#config.hdrLeftOff) return
    delete this.#config.hdrLeftOff
    void this.#saveConfig()
  }

  /** The first steps were gone through: they are not shown again for themselves. */
  markFirstSteps(): void {
    if (!this.#config.firstSteps) return
    delete this.#config.firstSteps
    void this.#saveConfig()
  }

  /** The notice that the player is counted was closed or used: it is not shown again. */
  markCountSaid(): void {
    if (this.#config.countSaid) return
    this.#config.countSaid = true
    void this.#saveConfig()
  }

  /** The news of `version` were closed: they are shown again only on request. */
  markNewsSeen(version: string): void {
    if (this.#config.newsSeen === version) return
    this.#config.newsSeen = version
    void this.#saveConfig()
  }

  /** The team's message `id` was closed: it is not shown again. */
  markMessageSeen(id: string): void {
    const seen = this.#config.messagesSeen ?? []
    if (seen.includes(id)) return
    this.#config.messagesSeen = [...seen, id].slice(-MESSAGES_KEPT)
    void this.#saveConfig()
  }

  /** Count this player's games by version, or not (live_count.rs reads the saved choice before each message). */
  setCountPlays(on: boolean): void {
    this.#config.countPlays = on
    void this.#saveConfig()
  }

  /** The launcher's language; '' follows the system's. The window shows it at once. */
  setLanguage(setting: '' | Lang): void {
    this.#config.language = setting
    i18n.setLang(pickLanguage(setting, navigator.languages))
    void this.#saveConfig()
  }

  /** How many settings of a tab differ from their default: the rows the page marks as changed (`tabModifiedCount`). */
  modifiedCount(tab: SettingsTabId): number {
    return tabModifiedCount(tab, {
      config: this.#config,
      values: this.values,
      definitions: this.definitions,
      defaultLaunch: this.#defaultLaunch,
      // The window's own rows are not counted (`tabModifiedCount`).
      app: { language: this.#config.language, theme: this.theme, uiSize: 'auto' },
    })
  }

  /** Puts a tab's settings and launch options back to their defaults. Paths, language and theme stay. */
  async resetTab(tab: SettingsTabId): Promise<void> {
    await this.#resetTabs([tab])
  }

  /** Puts the settings and launch options of every tab back to their defaults, and keeps what they were. */
  async resetAll(): Promise<void> {
    const kept: Reset = {
      before: { values: this.values, launch: $state.snapshot(this.#config.launch) },
      ps5ProReplaced: $state.snapshot(this.#config.ps5ProReplaced),
    }
    this.#change = null
    // (What PS5 Pro replaced goes to its default with the rest, not back to what it was.)
    this.#config.ps5ProReplaced = null
    await this.#resetTabs(Object.keys(SETTINGS_LAYOUT) as SettingsTabId[])
    this.#reset = kept
  }

  /** There is a reset of every option to undo. */
  get canUndoReset(): boolean {
    return this.#reset !== null
  }

  /** Puts back what `resetAll` replaced, save what was changed since. */
  async undoReset(): Promise<void> {
    const reset = this.#reset
    if (!reset) return
    this.#reset = null
    const { launch, values } = reset.before
    const now = this.values
    const changes: Values = {}
    for (const [key, value] of Object.entries(values)) {
      if (!(key in now)) changes[key] = value
    }
    for (const key of Object.keys(launch) as (keyof LaunchOptions)[]) {
      if (this.#config.launch[key] !== this.#defaultLaunch[key]) continue
      Object.assign(this.#config.launch, { [key]: launch[key] })
    }
    // (Of a console or a PS5 Pro picture chosen since, what goes with it stands already.)
    if (!this.#config.ps5ProReplaced && this.#config.launch.console === launch.console) {
      this.#config.ps5ProReplaced = reset.ps5ProReplaced
    }
    void this.#saveConfig()
    if (Object.keys(changes).length > 0) this.#pending = { ...this.#pending, ...changes }
    await this.flush()
  }

  async #resetTabs(tabs: readonly SettingsTabId[]): Promise<void> {
    const values = this.values
    const settingKeys: string[] = []
    const launchKeys: (keyof LaunchOptions)[] = []
    for (const { rows } of tabs.flatMap((tab) => SETTINGS_LAYOUT[tab])) {
      for (const { source } of rows) {
        if (source.kind === 'setting') settingKeys.push(source.key)
        else if (source.kind === 'f1') settingKeys.push(MENU_PREFIX + source.key)
        else if (source.kind === 'launch') launchKeys.push(source.key)
      }
    }
    if (tabs.includes('advanced')) {
      for (const definition of unplacedDefinitions(this.definitions)) {
        if (!definition.launchOnly) settingKeys.push(definition.key)
      }
    }

    let launchChanged = false
    if (launchKeys.includes('console') && this.#config.ps5ProReplaced) {
      this.#undoPs5Pro()
      launchChanged = true
    }
    const changes: Values = {}
    for (const key of launchKeys) {
      if (this.#config.launch[key] === this.#defaultLaunch[key]) continue
      Object.assign(this.#config.launch, { [key]: this.#defaultLaunch[key] })
      launchChanged = true
      // Kept in settings.ini too (`setLaunch`).
      if (key === 'resolution') changes[RESOLUTION] = this.#defaultLaunch.resolution
    }
    if (launchKeys.includes('console') && PICTURE_PRESET in values) changes[PICTURE_PRESET] = 'default'
    if (launchChanged) void this.#saveConfig()

    for (const key of settingKeys) {
      if (key in values) changes[key] = 'default'
    }
    if (Object.keys(changes).length > 0) this.#pending = { ...this.#pending, ...changes }
    await this.flush()
  }

  /**
   * The MFG Unlocker switch (PLAY drawer and SETTINGS): the option, and when it goes on the DLSS frame generator and, from
   * off or default, 2x frame generation; when it goes off, DLSS frame generation off (`mfgUnlockerWrites`; `hardware`
   * tells whether a default generator is DLSS). An FSR setup stays. The two parts go together: the settings are written
   * at once, and when settings.ini refuses them the option goes back to what it was (`error` says why). The game's F1
   * menu file follows (`mfgUnlockerMenuWrite`): an "off" takes its own choice out, which would stand otherwise (the
   * launcher's off is the option's default, under which PLAY says nothing over the F1 choice).
   */
  setMfgUnlocker(on: boolean, hardware?: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null): void {
    const before = this.#config.launch.useMfgUnlocker
    const writes = mfgUnlockerWrites(on, this.values, hardware)
    this.setLaunch('useMfgUnlocker', writes.useMfgUnlocker)
    for (const { key, value } of writes.settings) this.setValue(key, value)
    const menu = mfgUnlockerMenuWrite(on, this.values)
    if (menu) this.setValue(menu.key, menu.value)
    if (writes.settings.length === 0 || writes.useMfgUnlocker === before) return
    // A switch made while an earlier one is still being written goes back, if refused, to where that one would.
    if (this.#mfgWrites === 0) this.#mfgAgreed = before
    this.#mfgWrites++
    const attempt = ++this.#mfgSwitch
    void this.#writeValues((written) => {
      this.#mfgWrites--
      if (written) this.#mfgAgreed = writes.useMfgUnlocker
      else if (attempt === this.#mfgSwitch && this.#config.launch.useMfgUnlocker === writes.useMfgUnlocker) {
        this.setLaunch('useMfgUnlocker', this.#mfgAgreed)
      }
    })
  }

  /**
   * Once per PC: the MFG Unlocker on for an RTX 20/30, off for another card (the player's own choice then stays).
   * On an RTX 20/30 it also writes the DLSS generator when the file names none, so that F1 goes to DLSS the first
   * time frame generation is turned on; frame generation itself is never touched. The settings' reads are waited for,
   * and nothing is written where the last one failed: a generator the file already names is kept.
   */
  async applyMfgDefault(hardware: Pick<Hardware, 'gpu' | 'vendor' | 'series'> | null | undefined): Promise<void> {
    await this.#readsEnd()
    const want = applyMfgDefault(hardware, this.#config.launch.useMfgUnlocker)
    if (want === null) return
    this.setLaunch('useMfgUnlocker', want)
    if (want && this.#hasRead && settingValue(this.values, 'frame_generator') === 'default') {
      this.setValue('frame_generator', 'dlss')
    }
  }

  /**
   * Resolves when nothing is waiting to be written, no write is in flight and no path is being checked (the start of a
   * run waits for it).
   */
  async flush(): Promise<void> {
    for (;;) {
      void this.#writeValues()
      const config = this.#configQueue
      const settings = this.#settingsQueue
      await Promise.all([config, settings, ...this.#pathChanges])
      if (
        config === this.#configQueue &&
        settings === this.#settingsQueue &&
        this.#pathChanges.length === 0 &&
        Object.keys(this.#pending).length === 0
      )
        return
    }
  }

  /** Writes config.json after the writes before it; never rejects. */
  #saveConfig(): Promise<void> {
    const snapshot = $state.snapshot(this.#config) as Config
    this.#busy++
    const write = this.#configQueue.then(() => this.#commands.saveConfig(snapshot))
    this.#configQueue = write.then(
      () => {
        this.#configError = null
        this.#saves++
        this.#busy--
      },
      (error: unknown) => {
        this.#configError = messageOf(error)
        this.#busy--
      },
    )
    return this.#configQueue
  }

  /**
   * Writes the changes waiting for settings.ini, after the writes before it; resolves when that write is done.
   * `onAnswer` runs with true once this batch is written, with false when it is not (refused, or no data folder), before
   * the queue moves on: what it changes is waited for by `flush`.
   */
  #writeValues(onAnswer?: (written: boolean) => void): Promise<void> {
    clearTimeout(this.#timer)
    this.#timer = undefined
    const batch = this.#pending
    if (Object.keys(batch).length === 0) return this.#settingsQueue
    this.#pending = {}

    const dataDir = this.#config.paths.dataDir
    if (!dataDir) {
      this.#valuesError = t('settings.error.no_data_dir')
      onAnswer?.(false)
      return this.#settingsQueue
    }

    // Shown as written from here on; the answer of the last write replaces the whole table.
    const loaded: Values = { ...this.#loaded }
    for (const [key, value] of Object.entries(batch)) {
      if (value === 'default') delete loaded[key]
      else loaded[key] = value
    }
    this.#loaded = loaded

    this.#busy++
    this.#valueWrites++
    this.#loadRequest++
    const write = this.#settingsQueue.then(() => this.#commands.saveSettings(dataDir, { ...batch }))
    this.#settingsQueue = write.then(
      (result) => {
        this.#valueWrites--
        this.#valuesError = null
        this.#readError = null
        this.#saves++
        if (this.#valueWrites === 0) {
          this.#loaded = result
          this.#followFile()
        }
        this.#busy--
        onAnswer?.(true)
      },
      async (error: unknown) => {
        this.#valueWrites--
        this.#valuesError = messageOf(error)
        this.#busy--
        onAnswer?.(false)
        // The file is the truth: read it again unless another write is on its way.
        if (this.#valueWrites === 0) await this.loadValues()
      },
    )
    return this.#settingsQueue
  }
}
