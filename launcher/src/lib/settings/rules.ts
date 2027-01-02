import type { Definition, Hardware, LaunchOptions, Package, Values } from '../backend/types'
import type { MessageId } from '../i18n/index.svelte'
import { onMac } from '../util'

/** What the rules read: the launch options as they are and by default, the title settings, the definitions. */
export interface RuleState {
  launch: LaunchOptions
  defaultLaunch: LaunchOptions
  /** The title settings as they show (an absent key is `default`). */
  values: Values
  definitions: readonly Definition[]
}

/** The value of a title setting; a setting that is not in the file is at `default`. */
export function settingValue(values: Values, key: string): string {
  return values[key] ?? 'default'
}

export function isTitleModified(values: Values, key: string): boolean {
  return settingValue(values, key) !== 'default'
}

export function isLaunchModified(
  launch: LaunchOptions,
  defaultLaunch: LaunchOptions,
  key: keyof LaunchOptions,
): boolean {
  return launch[key] !== defaultLaunch[key]
}

/** A definition that is not launch-only is a title setting; anything else (resolution too) is a launch option. */
export function isFieldModified(state: RuleState, key: string): boolean {
  if (key === 'resolution') return state.launch.resolution !== state.defaultLaunch.resolution
  const definition = state.definitions.find((d) => d.key === key)
  if (definition && !definition.launchOnly) return isTitleModified(state.values, key)
  return isLaunchModified(state.launch, state.defaultLaunch, key as keyof LaunchOptions)
}

export interface DlssFgStack {
  checked: boolean
  dlssReady: boolean
  streamlineReady: boolean
  mfgReady: boolean
  missingIds: string[]
}

/** Which of the packages DLSS frame generation needs are there; `packages` null (or empty) is "not checked yet". */
export function dlssFgStackState(packages: readonly Package[] | null): DlssFgStack {
  if (!packages || packages.length === 0) {
    return { checked: false, dlssReady: false, streamlineReady: false, mfgReady: false, missingIds: [] }
  }
  const ok = (id: string) => {
    const found = packages.find((pkg) => pkg.id === id)
    return !!found && found.status !== 'Missing'
  }
  const dlssReady = ok('dlss')
  const streamlineReady = ok('streamline')
  const mfgReady = ok('mfg')
  const missingIds: string[] = []
  if (!dlssReady) missingIds.push('dlss')
  if (!streamlineReady) missingIds.push('streamline')
  if (!mfgReady) missingIds.push('mfg')
  return { checked: true, dlssReady, streamlineReady, mfgReady, missingIds }
}

/** Why a setting is greyed out; the texts are the rows' `off` ids (layout.ts). */
export type DimReason = 'upscaler-off' | 'dlss-only' | 'dlss-only-fsr-rcas' | 'sharpening-off' | 'frame-generation-off'

/** Contextual dimming of the upscaling and frame generation settings (legacy `getFieldDimState`). */
export function getFieldDimState(key: string, values: Values): { disabled: boolean; reason?: DimReason } {
  const upscaler = settingValue(values, 'upscaler')
  const frameGeneration = settingValue(values, 'frame_generation')
  const frameGenerationOff = frameGeneration === 'default' || frameGeneration === 'off'

  if (key === 'upscaler_mode' || key === 'upscaler_sharpening') {
    if (upscaler === 'off') return { disabled: true, reason: 'upscaler-off' }
  }
  if (key === 'dlssPreset' || key === 'ray_reconstruction') {
    if (upscaler === 'off' || upscaler === 'fsr' || upscaler === 'xess') return { disabled: true, reason: 'dlss-only' }
  }
  if (key === 'upscaler_sharpener') {
    if (upscaler === 'off' || upscaler === 'fsr') return { disabled: true, reason: 'dlss-only-fsr-rcas' }
    if (settingValue(values, 'upscaler_sharpening') === 'off') return { disabled: true, reason: 'sharpening-off' }
  }
  if (key === 'frame_generator') {
    if (frameGenerationOff) return { disabled: true, reason: 'frame-generation-off' }
  }
  return { disabled: false }
}

/** The options of one part: a space ahead of the next LEONIDA_NAME= parts two (`apart` in process.rs); a quoted value stays whole. */
function apart(part: string): string[] {
  return /^[^=]*=\s*["']/.test(part) ? [part] : part.split(/\s+(?=LEONIDA_[A-Z0-9_]{1,64}=)/)
}

/**
 * The advanced options as PLAY reads them (src-tauri/src/process.rs `parse_advanced`, Mandy's rules): the variables it
 * passes, the last value of each, and the parts it does not pass: not NAME=value, a NAME that is not LEONIDA_ then 1-64
 * of A-Z 0-9 _, or a value with a double quote. A value's surrounding quotes are taken off.
 */
function parseAdvanced(text: string): { values: Map<string, string>; wrong: string[] } {
  const values = new Map<string, string>()
  const wrong: string[] = []
  for (const raw of text.split(/[;\r\n]+/).flatMap(apart)) {
    const part = raw.trim()
    if (!part) continue
    const at = part.indexOf('=')
    const name = at < 0 ? part : part.slice(0, at).trim()
    let value = at < 0 ? '' : part.slice(at + 1).trim()
    if (value.length >= 2 && value[0] === value[value.length - 1] && (value[0] === '"' || value[0] === "'")) {
      value = value.slice(1, -1)
    }
    if (at < 0 || !/^LEONIDA_[A-Z0-9_]{1,64}$/.test(name) || /["\0]/.test(value)) wrong.push(part)
    else values.set(name, value)
  }
  return { values, wrong }
}

/** The parts of the advanced options that are not passed (`parseAdvanced`). */
export function advancedWrongParts(text: string): string[] {
  return parseAdvanced(text).wrong
}

/**
 * The cache folder a LEONIDA_CACHE_DIR in the advanced options names, as a run takes it (process.rs `run_cache_dir`):
 * the last one passed; '' when there is none or it is empty (the configured folder is used then).
 */
export function advancedCacheDir(text: string): string {
  return parseAdvanced(text).values.get('LEONIDA_CACHE_DIR') ?? ''
}

/** The value a variable of the advanced options has for a run (the last one passed); '' when it is not there. */
export function advancedValue(text: string, name: string): string {
  return parseAdvanced(text).values.get(name)?.trim() ?? ''
}

/** What the rules below know a card by. */
type Card = Pick<Hardware, 'gpu' | 'vendor' | 'series'>

/**
 * The name the rules below go by: the card's own, or, where it says nothing of an NVIDIA card that is one (a tool had
 * scrambled it), one of its series.
 */
export function cardName(hardware: Card | null | undefined): string {
  return hardware?.series ? `NVIDIA GeForce RTX ${hardware.series}60` : (hardware?.gpu ?? '')
}

/** An RTX 20 or 30 card: the only ones without DLSS frame generation of their own, where the MFG Unlocker is worth having. */
export function isRtx20or30(hardware: Card | null | undefined): boolean {
  return /rtx\s*(20|30)\d0/i.test(cardName(hardware))
}

/**
 * A GeForce RTX 50 card, or a workstation one of its generation (Blackwell), by its name: DLSS 5 (Neural Rendering) runs
 * there with NVIDIA's own DLL. The game's rule (`is_nvidia_blackwell_description` in crates/leonida-gpu/src/host.rs):
 * change both together. No name yet is not one.
 */
export function isRtx50(hardware: Card | null | undefined): boolean {
  const name = cardName(hardware).toUpperCase()
  if (name.includes('BLACKWELL')) return true
  // An RTX 5000 is a Turing (Quadro) or an Ada card.
  if (name.includes('QUADRO') || name.includes('RTX 5000') || /\bADA\b/.test(name)) return false
  return name.includes('RTX 50')
}

/** The workstation cards of the Ampere series (`RTX A4000`) and of the Ada one (`RTX 4000 Ada Generation`). */
const AMPERE_WORKSTATION = /^A(?:400|500|1000|2000|3000|4000|4500|5000|5500|6000)$/
const ADA_WORKSTATION = /^(?:2000|3000|3500|4000|5000|6000)$/

/**
 * A GeForce RTX 20, 30 or 40 card (RTX 2050 to 4090, Ti and D too), or a workstation RTX of the Ampere or Ada series, by
 * its name: DLSS 5 (Neural Rendering) runs there only through the unsigned, third-party compatibility build
 * (`dlss-nr-compat`). The game's rule (`earlier_rtx` in crates/leonida-gpu/src/dlssnr.rs): change both together. No name
 * yet is not one.
 */
export function isRtx20to40(hardware: Card | null | undefined): boolean {
  const words = cardName(hardware).toUpperCase().split(/\s+/).filter(Boolean)
  const at = words.indexOf('RTX')
  const model = words[at + 1]
  if (at < 0 || !model) return false
  if (at > 0 && words[at - 1] === 'GEFORCE') return /^[234]0[1-9]\d(?:TI|D)?$/.test(model)
  // Workstation cards: "RTX" first, or after "NVIDIA".
  if (at > 0 && !(at === 1 && words[0] === 'NVIDIA')) return false
  const rest = words
    .slice(at + 2)
    .join(' ')
    .replace(/ ?\b(?:LAPTOP|MOBILE)(?: GPU)?$/, '')
  return (
    (AMPERE_WORKSTATION.test(model) && /^(?:(?:6|8|12)GB)?$/.test(rest)) ||
    (ADA_WORKSTATION.test(model) && /^(?:SFF )?ADA(?: GENERATION)?$/.test(rest))
  )
}

/** An RTX card Frame Warp (NVIDIA Reflex 2) is offered on: the GeForce RTX 20 to 50 and the workstation ones beside them. */
export function isRtxCard(hardware: Card | null | undefined): boolean {
  return isRtx50(hardware) || isRtx20to40(hardware)
}

/** The least memory of its own a card has for the native engine by default: cards of 8 GB say a little less. */
const NATIVE_VRAM = 7.5 * 1024 ** 3

/**
 * A card PLAY starts the native engine on until the player chooses one: an RTX, or a Radeon RX 6000 or newer, with 8 GB or
 * more, on Windows. Every other card, Intel's among them, starts with the stable one.
 */
export function nativeByDefault(hardware: Hardware | null | undefined): boolean {
  if (!hardware || (hardware.platform ?? 'windows') !== 'windows' || (hardware.vramBytes ?? 0) < NATIVE_VRAM)
    return false
  return isRtxCard(hardware) || /\bRX\s*[679]\d{3}(?!\d)/i.test(cardName(hardware))
}

/** A Radeon RX 6000 by its name, under Windows: with Linux another driver runs it. */
export function isRx6000(hardware: Hardware | null | undefined): boolean {
  return (hardware?.platform ?? 'windows') === 'windows' && /\bRX\s*6\d{3}(?!\d)/i.test(cardName(hardware))
}

/**
 * The settings.ini key of DLSS 5 (Neural Rendering): `off` or `on`, absent (`default`) reading as the game's default,
 * off. The game's F1 menu writes it while it runs, so SETTINGS shows what F1 left at the next read of settings.ini.
 */
export const NEURAL_RENDERING = 'neural_rendering'

/** DLSS 5 (Neural Rendering) is on in settings.ini. */
export function neuralRenderingOn(values: Values): boolean {
  return settingValue(values, NEURAL_RENDERING) === 'on'
}

/** DLSS 5 (Neural Rendering) is turned on while frame generation is too: a pairing not tested yet (a warning, nothing blocked). */
export function dlssNrWithFrameGeneration(values: Values): boolean {
  return neuralRenderingOn(values) && !['default', 'off'].includes(settingValue(values, 'frame_generation'))
}

/** A GeForce RTX 40 or 50 card by its name: DLSS frame generation goes through NVIDIA Streamline there by itself. */
export function isRtx40or50(hardware: Card | null | undefined): boolean {
  return /\brtx\s*[45]0[5-9]0\b/i.test(cardName(hardware))
}

/**
 * DLSS frame generation is on, on a card where the game would take NVIDIA Streamline for it, and Streamline is not
 * installed (`packages` read and the package Missing): the game then shows the frames itself, less evenly. The
 * generator left at its default is DLSS on these cards.
 */
export function streamlineWanting(
  values: Values,
  hardware: Card | null | undefined,
  packages: readonly Package[],
): boolean {
  return (
    isRtx40or50(hardware) &&
    !['default', 'off'].includes(settingValue(values, 'frame_generation')) &&
    ['default', 'dlss'].includes(settingValue(values, 'frame_generator')) &&
    packages.some((p) => p.id === 'streamline' && p.status === 'Missing')
  )
}

/**
 * DLSS Ray Reconstruction is on, on a card that has it and with DLSS as the upscaler (left at its default, it is DLSS
 * there), and its DLL is not installed: the game then runs with the driver's copy, or upscales as usual.
 */
export function rayReconstructionWanting(
  values: Values,
  hardware: Card | null | undefined,
  packages: readonly Package[],
): boolean {
  return (
    hasDlss(hardware) &&
    settingValue(values, 'dlss_rr') === 'on' &&
    ['default', 'dlss'].includes(settingValue(values, 'upscaler')) &&
    packages.some((p) => p.id === RAY_RECONSTRUCTION_PACKAGE && p.status === 'Missing')
  )
}

/** What turning the MFG Unlocker on or off writes: the option itself and the game settings that go with it. */
export interface MfgUnlockerWrites {
  useMfgUnlocker: boolean
  settings: { key: string; value: string }[]
}

const NVIDIA_VENDOR = 0x10de

/**
 * The one NVIDIA rule (the runtime packages, the driver profile row, the upscaling preset): an NVIDIA card by its PCI
 * vendor, or by its name where the vendor is not known, or a card whose name is not known yet (legacy `isNvidiaGpu`).
 * The vendor first: an RTX 3060 Ti whose name a tool had scrambled was taken for another maker's, and got neither DLSS
 * nor Streamline.
 */
export function isNvidiaOrUnknown(hardware: Card | null | undefined): boolean {
  if (hardware?.vendor) return hardware.vendor === NVIDIA_VENDOR
  return !hardware?.gpu || /nvidia|geforce|\b(rtx|gtx)|\bquadro\b|\btitan\b/i.test(hardware.gpu)
}

/** A card named and not an NVIDIA one (AMD, Intel...): no DLSS there. No name yet is not "known". */
function isKnownNonNvidia(hardware: Card | null | undefined): boolean {
  return !isNvidiaOrUnknown(hardware)
}

/** The chip of a Mac, by its name ("Apple M4 Max"). */
export function isApple(hardware: Card | null | undefined): boolean {
  return /^Apple /.test(hardware?.gpu ?? '')
}

/** What a small Mac has at the most. The game's own bound is the same: `SMALL_MAC` in limit.rs, and mandy.sh. */
const SMALL_MAC = 18 * 2 ** 30

/** A Mac with 16 or 18 GB: the card has to do with half of it, and the whole game does not fit. */
export function isSmallMac(hardware: Pick<Hardware, 'gpu' | 'memoryBytes'> | null | undefined): boolean {
  const memory = hardware?.memoryBytes ?? 0
  return isApple(hardware as Card) && memory > 0 && memory <= SMALL_MAC
}

/** Whether a Mac's chip traces rays, which those before the M3 do not: the game has none there, whatever is set. */
export function macTracesRays(hardware: Pick<Hardware, 'gpu'> | null | undefined): boolean {
  return Number(/^Apple M(\d+)\b/.exec(hardware?.gpu ?? '')?.[1] ?? 0) >= 3
}

/** The card runs DLSS: a GeForce or workstation RTX by its name (no name yet is not known to), and a Mac, whose MetalFX answers to that name (docs/macos.md). */
export function hasDlss(hardware: Card | null | undefined): boolean {
  if (isApple(hardware)) return true
  return isNvidiaOrUnknown(hardware) && /\brtx\b/i.test(cardName(hardware))
}

/** The package of nvngx_dlssd.dll, which DLSS Ray Reconstruction (`dlss_rr`) runs with. */
export const RAY_RECONSTRUCTION_PACKAGE = 'dlss-rr'

/** The package of Intel's libxess.dll, which the upscaler XeSS runs with. */
export const XESS_UPSCALER_PACKAGE = 'xess-sr'

/**
 * XeSS is the upscaler and Intel's file is not there, or is another one: the game then keeps the upscaler it would have
 * without it.
 */
export function xessUpscalerWanting(values: Values, packages: readonly Package[]): boolean {
  return (
    settingValue(values, 'upscaler') === 'xess' &&
    packages.some((p) => p.id === XESS_UPSCALER_PACKAGE && p.status !== 'Verified')
  )
}

/** The package of Microsoft's DirectStorage, which the textures for the card need (card_textures.rs has the same name). */
export const DIRECTSTORAGE_PACKAGE = 'dstorage'

/** The packages only an NVIDIA card can use: DLSS (its variants), Streamline and the MFG Unlocker. */
const NVIDIA_PACKAGES = /^(dlss|streamline|mfg)/

/**
 * The one rule for the runtime packages a card uses (legacy `autoInstallRuntimes`' filter): DLSS, Streamline and the
 * MFG Unlocker only on an NVIDIA card or one not known yet, the MFG Unlocker only on an RTX 20 or 30, Ray
 * Reconstruction only on an RTX (its option can be turned on in the game, where nothing installs it), the others
 * (Agility SDK, SDL, FSR) everywhere, but none on a Mac: they are for Windows. What the card does not use is neither installed by itself nor counted as a
 * problem.
 */
export function runtimeNeeded(id: string, hardware: Card | null | undefined): boolean {
  // (Frame generation: the other packages are for Windows, or for cards no Mac has.)
  if (onMac()) return id === 'fsr'
  if (id === RAY_RECONSTRUCTION_PACKAGE) return hasDlss(hardware)
  return (!NVIDIA_PACKAGES.test(id) || !isKnownNonNvidia(hardware)) && (id !== 'mfg' || isRtx20or30(hardware))
}

/** The package of AMD's denoiser, which FSR Ray Regeneration (`fsr_rr`) runs with. */
export const RAY_REGENERATION_PACKAGE = 'fsr-rr'

/**
 * A Radeon of the RX 9000 series on Windows, the cards AMD's denoiser is made for (the game's `is_rx_9000`), by its name.
 * Linux names the driver too (RADV): the game does not offer it there.
 */
export function isRx9000(hardware: Card | null | undefined): boolean {
  const name = hardware?.gpu ?? ''
  return /\bradeon\b.*\b(RX 9\d{3}|R9700)/i.test(name) && !/\bRADV\b/i.test(name)
}

/**
 * The missing runtime packages that install themselves (legacy `autoInstallRuntimes`): the Missing ones this card
 * uses (`runtimeNeeded`), and AMD's denoiser on the cards it is for: its option can be turned on in the game, where
 * nothing installs it. A package on disk (Verified, or Installed with other files) is not touched.
 */
export function autoInstallIds(packages: Package[], hardware: Card | null | undefined): string[] {
  const wanted = (p: Package): boolean =>
    p.id === RAY_REGENERATION_PACKAGE ? isRx9000(hardware) : !p.onRequest && runtimeNeeded(p.id, hardware)
  return packages.filter((p) => p.status === 'Missing' && wanted(p)).map((p) => p.id)
}

/**
 * A package installed only on request (Intel's XeSS, fetched when the player picks XeFG or XeSS) that is not on disk: nothing
 * installs it by itself and PC SETUP does not count it as missing. Once on disk it is checked like the others.
 */
export function optionalAndMissing(pkg: Pick<Package, 'onRequest' | 'status'>): boolean {
  return !!pkg.onRequest && pkg.status === 'Missing'
}

/** DittoSR's choice of each setting that has one. The game takes it only with a file no package brings. */
const DITTO_CHOICES: Readonly<Record<string, string>> = { upscaler: 'dittosr', frame_generator: 'ditto' }

/**
 * Whether a setting offers `choice`: DittoSR's only while its file is there (`found`), or when it is the player's own
 * choice already (`current`), which then stays on view with `dittoMissing`'s sentence.
 */
export function offeredWithDitto(key: string, choice: string, current: string, found: boolean | null): boolean {
  return choice !== DITTO_CHOICES[key] || found === true || current === choice
}

/** DittoSR is the player's choice for this setting and its file is not there: what to say of it, else null. */
export function dittoMissing(key: string, current: string, found: boolean | null): MessageId | null {
  if (found !== false || current !== DITTO_CHOICES[key]) return null
  return key === 'upscaler' ? 'settings.upscaling.ditto.no_upscaler' : 'settings.upscaling.ditto.no_generator'
}

/** An Intel card by its name (Arc, Iris Xe...); no name yet is not Intel. */
export function isIntelGpu(hardware: Card | null | undefined): boolean {
  return !!hardware?.gpu && /\bintel\b|\barc\b/i.test(hardware.gpu)
}

/** XeFG (Intel XeSS frame generation) is the frame generator, on a card where Intel's SDK makes 2× only (not Intel). */
export function xefgTwoTimesOnly(values: Values, hardware: Card | null | undefined): boolean {
  return settingValue(values, 'frame_generator') === 'xefg' && !isIntelGpu(hardware)
}

/** A frame generation choice past 2× (3x, 4x...), which XeFG off Intel cards does not make. */
export function pastTwoTimes(value: string): boolean {
  const m = /^(\d+)x$/i.exec(value)
  return !!m && Number(m[1]) > 2
}

/**
 * What else a game setting's change writes for XeFG, as the game's own menu does: XeFG picked off an Intel card while
 * frame generation is past 2× brings it to 2×. Empty when there is nothing to change.
 */
export function xefgWrites(
  key: string,
  value: string,
  values: Values,
  hardware: Card | null | undefined,
): { key: string; value: string }[] {
  if (key !== 'frame_generator' || value !== 'xefg' || isIntelGpu(hardware)) return []
  return pastTwoTimes(settingValue(values, 'frame_generation')) ? [{ key: 'frame_generation', value: '2x' }] : []
}

/**
 * The one rule for the MFG Unlocker switch (the PLAY drawer's card and SETTINGS › Upscaling share it), symmetric.
 * On: selects DLSS as the frame generator and, when frame generation is off or default, turns it on at 2x (a 3x or
 * more the player chose stays). Off: when frame generation is on (neither off nor default) and the generator is DLSS,
 * turns frame generation off; the generator itself is not changed. The generator is DLSS when `frame_generator` is
 * `dlss`, or when it is `default` ("DLSS where the card has it", the common case on an RTX 20/30 after the boot-time
 * default) and the card is not known to be non-NVIDIA (`hardware` null or without a name: it is DLSS). An FSR or other
 * non-DLSS frame generation stays. A setting that already has the value is not written.
 */
export function mfgUnlockerWrites(on: boolean, values: Values, hardware?: Card | null): MfgUnlockerWrites {
  const settings: MfgUnlockerWrites['settings'] = []
  const frameGeneration = settingValue(values, 'frame_generation')
  const generator = settingValue(values, 'frame_generator')
  if (on) {
    if (generator !== 'dlss') settings.push({ key: 'frame_generator', value: 'dlss' })
    if (frameGeneration === 'default' || frameGeneration === 'off') {
      settings.push({ key: 'frame_generation', value: '2x' })
    }
  } else if (frameGeneration !== 'default' && frameGeneration !== 'off') {
    const dlss = generator === 'dlss' || (generator === 'default' && !isKnownNonNvidia(hardware))
    if (dlss) settings.push({ key: 'frame_generation', value: 'off' })
  }
  return { useMfgUnlocker: on, settings }
}

/** The values of the game's F1 menu file the launcher reads come with settings.ini's, after this prefix (settings.rs `MENU_PREFIX`). */
export const MENU_PREFIX = 'menu_style.'

/** The launch options whose choice the game's F1 menu keeps in its own file (menu_style.ini), by their key there. */
const F1_KEPT: Partial<Record<keyof LaunchOptions, string>> = {
  displayMode: 'display_mode',
  streamBudget: 'stream_budget',
  cardBudget: 'card_budget',
  useMfgUnlocker: 'mfg_unlocker',
}

/**
 * The game's F1 menu choice for the launch option `key`, while the launcher leaves that option at its default: PLAY
 * passes nothing for it then and the game takes the F1 choice, so the row shows it. Null for another option, an option
 * the launcher changed, or no F1 choice in the file.
 */
export function f1Choice(
  key: keyof LaunchOptions,
  launch: LaunchOptions,
  defaultLaunch: LaunchOptions,
  values: Values,
): string | null {
  const kept = F1_KEPT[key]
  if (kept === undefined || launch[key] !== defaultLaunch[key]) return null
  return values[MENU_PREFIX + kept] ?? null
}

/**
 * Whether the MFG Unlocker shows on (the PLAY drawer's card, SETTINGS › Upscaling): on in the launcher, or left off there
 * and on in the game's F1 menu (PLAY then says nothing over it, process.rs `mfg_off_said`).
 */
export function mfgUnlockerShown(launch: Pick<LaunchOptions, 'useMfgUnlocker'>, values: Values): boolean {
  return launch.useMfgUnlocker || values[MENU_PREFIX + F1_KEPT.useMfgUnlocker] === '1'
}

/**
 * What the MFG Unlocker switch writes into the F1 menu file: turned off, the file's own choice goes (`default`: no line,
 * off, as the game writes it), or it would stand under the launcher's off, the option's default; nothing otherwise (on,
 * the launcher passes the unlocker and the F1 row follows the game's start).
 */
export function mfgUnlockerMenuWrite(on: boolean, values: Values): { key: string; value: string } | null {
  const key = MENU_PREFIX + F1_KEPT.useMfgUnlocker
  return !on && values[key] !== undefined ? { key, value: 'default' } : null
}

const MFG_DEFAULT_KEY = 'mfgDefaultApplied'

/**
 * Once per PC: what the MFG Unlocker option should be set to (on for an RTX 20/30, off for every other card), or null
 * when nothing is to be done: no card name yet (the decision waits), it was made before (the player's own choice after
 * that is kept), the storage is unavailable, or the option already is what the card wants.
 */
export function applyMfgDefault(
  hardware: Card | null | undefined,
  current: boolean,
  storage: Pick<Storage, 'getItem' | 'setItem'> = window.localStorage,
): boolean | null {
  if (!hardware?.gpu) return null
  try {
    if (storage.getItem(MFG_DEFAULT_KEY) === '1') return null
    storage.setItem(MFG_DEFAULT_KEY, '1')
  } catch {
    return null
  }
  const want = isRtx20or30(hardware)
  return current !== want ? want : null
}
