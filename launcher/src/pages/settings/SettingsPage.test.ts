import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import type { Backend } from '../../lib/backend'
import type { Config, Definition, TexturesAhead } from '../../lib/backend/types'
import { i18n } from '../../lib/i18n/index.svelte'
import { processStatus, testBackend, type TestBackendOptions } from '../../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../../lib/state/motion.svelte'
import type { Stores } from '../../lib/state/stores'
import { unplacedDefinitions } from '../../lib/settings/layout'

const env: MotionEnv = {
  now: () => Date.now(),
  setTimer: () => () => {},
  listen: () => () => {},
  visible: () => true,
  focused: () => Promise.resolve(true),
  onFocusChanged: () => Promise.resolve(() => {}),
  reducedMotion: () => ({ matches: true, onChange: () => () => {} }),
  minimized: () => Promise.resolve(false),
  onResized: () => Promise.resolve(() => {}),
}

const def = (key: string, choices: string[] = [], advanced = false, more: Partial<Definition> = {}): Definition => ({
  key,
  label: key,
  description: '',
  choices,
  defaultDetail: null,
  advanced,
  launchOnly: false,
  ...more,
})
const QUALITY = ['low', 'medium', 'high', 'ultra']
const definitions: Definition[] = [
  def('hdr', ['off', 'on'], false, { defaultDetail: 'off' }),
  def('frame_rate', ['30', '40', '60']),
  def('texture_detail', ['full', '1 level down', '2 levels down'], false, { defaultDetail: 'full' }),
  def(
    'gamma',
    Array.from({ length: 31 }, (_, i) => String(i)),
    false,
    { description: 'The picture’s gamma, 2.4 at the title’s default of 15 (gamma x 0.0533 + 1.6).' },
  ),
  def('motion_blur', ['off', 'on']),
  def('motion_blur_limit', ['4', '8', '12', '16', '24', '32'], false, { description: 'The title’s default is 16.' }),
  def('motion_blur_scale', ['0.25', '0.5', '0.75', '1', '1.5', '2']),
  def('upscaler', ['off', 'dlss', 'fsr', 'dittosr']),
  def('upscaler_mode', ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'], false, {
    defaultDetail: 'performance',
  }),
  def('upscaler_sharpening', ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1'], false, {
    defaultDetail: 'off',
  }),
  def('frame_generation', ['off', '2x', '3x', '4x'], false, { defaultDetail: 'off' }),
  def('frame_generator', ['dlss', 'fsr', 'mvfg', 'ditto']),
  def('reflex', ['off', 'on', 'boost'], false, { defaultDetail: 'on' }),
  def('taa', ['0', '1', '2']),
  def('sync_interval', ['1', '2', '3', '4']),
  def('scaling_mode', ['1/1', '2/3']),
  def('texture_sharpness', ['off', 'soft', 'full'], false, { defaultDetail: 'soft' }),
  def('anisotropic_16', ['off', 'on'], false, { defaultDetail: 'on' }),
  // not placed by any row
  def('first_person', ['off', 'on']),
  def('hud_scale', ['50%', '100%', '150%']),
  def('exposure', ['-1.0', '0.0', '+1.0']),
  // untested
  def('water_quality', QUALITY, true),
  def('mirror_quality', QUALITY, true),
  def('shadow_soft_shadows', QUALITY, true),
  def('rt_dynamic_shadows', ['off', 'on'], true),
  def('texture_distance_all', ['0.25', '0.5', '1', '2'], true),
  def('sample_cache', ['1.5x', '2x'], true),
]

let stores: Stores
let handle: ReturnType<typeof testBackend>

beforeEach(() => {
  i18n.setLang('en')
  localStorage.clear()
  localStorage.setItem('mfgDefaultApplied', '1')
  // PC SETUP was opened once on this PC already: the app starts on PLAY.
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  document.documentElement.removeAttribute('data-theme')
})

interface Options extends TestBackendOptions {
  values?: Record<string, string>
  gpu?: string
  vramGb?: number
  dialogs?: Partial<Backend['dialogs']>
  tab?: RegExp
}

/** The whole app on a test backend, opened on SETTINGS (and on `tab`). */
async function open(options: Options = {}) {
  handle = testBackend({
    ...options,
    commands: {
      loadSettings: async () => ({ ...options.values }),
      hardwareInfo: async () => ({
        gpu: options.gpu ?? 'NVIDIA GeForce RTX 3090',
        vramBytes: (options.vramGb ?? 24) * 2 ** 30,
        logicalCores: 16,
        os: 'Windows 11',
      }),
      ...options.commands,
    },
    bootstrap: options.bootstrap ?? ((boot) => ({ ...boot, definitions })),
  })
  const backend: Backend = { ...handle.backend, dialogs: { ...handle.backend.dialogs, ...options.dialogs } }
  render(App, { backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  await userEvent.setup().click(screen.getByRole('tab', { name: 'Settings' }))
  await screen.findByRole('navigation', { name: 'Settings sections' })
  if (options.tab) await goTab(options.tab)
}

const nav = () => screen.getByRole('navigation', { name: 'Settings sections' })
const goTab = (name: RegExp | string) => userEvent.setup().click(within(nav()).getByRole('button', { name }))
const rowOf = (label: string): HTMLElement => {
  const found = screen.getByText(label, { selector: 'b' }).closest<HTMLElement>('[data-row]')
  if (!found) throw new Error(`no row ${label}`)
  return found
}

describe('the tabs', () => {
  test('the page title sits in a word mask, so it can rise as the mockup does', async () => {
    await open()
    const heading = screen.getByRole('heading', { level: 2, name: 'Settings' })
    expect([...heading.querySelectorAll('.w > span')].map((w) => w.textContent)).toEqual(['Settings'])
  })

  test('are five, a dot on those with values changed from default; no controls (keys are set in the game)', async () => {
    await open({ values: { upscaler: 'dlss', frame_generation: '2x', first_person: 'on' } })
    const buttons = within(nav()).getAllByRole('button')
    expect(buttons.slice(0, 5).map((b) => b.querySelector('.l')?.textContent)).toEqual([
      'Image',
      'Display',
      'Game & Paths',
      'Launcher',
      'Advanced',
    ])
    // The number is said to a screen reader, and on hover.
    const image = within(nav()).getByRole('button', { name: /^Image/ })
    expect(image).toHaveAccessibleName(/2 changed from default$/)
    expect(image).toHaveAttribute('title', '2 changed from default')
    expect(image).toHaveAttribute('aria-current', 'page')
    expect(screen.getByTestId('changed-advanced')).toBeInTheDocument()
    for (const id of ['display', 'paths', 'launcher']) {
      expect(screen.queryByTestId(`changed-${id}`)).not.toBeInTheDocument()
    }
  })

  test('a value put at the default the game has anyway is not a change', async () => {
    await open({ values: { frame_generation: 'off', reflex: 'on', texture_detail: 'full' } })
    expect(screen.queryByTestId('changed-image')).not.toBeInTheDocument()
    expect(within(rowOf('Frame generation')).getByRole('radio', { name: 'Off' })).toBeChecked()
  })

  test('a tab shows its own sections; the others are gone', async () => {
    await open()
    expect(screen.getByRole('heading', { name: 'Smoothness' })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: 'Folders' })).not.toBeInTheDocument()
    await goTab(/^Game/)
    expect(screen.getByRole('heading', { name: 'Folders' })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: 'Smoothness' })).not.toBeInTheDocument()
    expect(within(nav()).getByRole('button', { name: /^Game/ })).toHaveAttribute('aria-current', 'page')
  })
})

describe('the sync interval', () => {
  test('has its row only when no frame-rate cap is set, and no search finds it otherwise', async () => {
    await open({ tab: /^Display/ })
    const row = () => screen.queryByText('V-Sync interval', { selector: 'b' })
    expect(row()).not.toBeInTheDocument()
    await stores.settings.setLaunch('advanced', 'LEONIDA_FRAME_RATE=0')
    await waitFor(() => expect(row()).toBeInTheDocument())
    await stores.settings.setLaunch('advanced', '')
    await waitFor(() => expect(row()).not.toBeInTheDocument())
    await userEvent.setup().type(screen.getByRole('searchbox'), 'V-Sync')
    expect(row()).not.toBeInTheDocument()
  })
})

describe('a change goes to the store of its source', () => {
  test('launch: a segmented control; the F1 menu’s file: a switch', async () => {
    await open()
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(within(rowOf('Graphics preset')).getByRole('radio', { name: 'Series S' }))
    expect(setLaunch).toHaveBeenLastCalledWith('console', 'series-s')
    await goTab(/^Game/)
    const skip = within(rowOf('Skip the opening film')).getByRole('switch')
    expect(skip).toHaveAttribute('aria-checked', 'false')
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(skip)
    expect(setValue).toHaveBeenLastCalledWith('menu_style.skip_intro', '1')
    expect(skip).toHaveAttribute('aria-checked', 'true')
  })

  test('on a Mac the launcher gets out of the way by itself: that is the default there', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    await open({ gpu: 'Apple M4 Max', tab: /^Launcher/ })
    const row = () => rowOf('Minimize the launcher during play')
    expect(within(row()).getByRole('switch')).toBeChecked()
    expect(row()).not.toHaveAttribute('data-changed')
    await userEvent.setup().click(within(row()).getByRole('switch'))
    expect(row()).toHaveAttribute('data-changed', 'true')
  })

  test('on a Mac PS5 Pro says MetalFX', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    await open({ gpu: 'Apple M4 Max', values: { picture_preset: 'ps5-pro' } })
    expect(rowOf('Graphics preset')).toHaveTextContent('PS5 Pro also sets MetalFX Quality and 2× frame generation.')
  })

  test('the graphics preset: PS5 Pro says what it also sets, keeps the other settings, and a console takes it off', async () => {
    const save = vi.fn(async (_dir: string, changes: Record<string, string>) => changes)
    await open({ values: { mirror_quality: 'low' }, commands: { saveSettings: save } as never })
    const row = () => within(rowOf('Graphics preset'))
    const user = userEvent.setup()
    expect(
      row()
        .getAllByRole('radio')
        .map((r) => r.textContent?.trim()),
    ).toEqual(['Series S', 'Series X', 'PS5 Pro'])
    await user.click(row().getByRole('radio', { name: 'PS5 Pro' }))
    expect(row().getByRole('radio', { name: 'PS5 Pro' })).toBeChecked()
    expect(rowOf('Graphics preset')).toHaveTextContent('PS5 Pro also sets DLSS Quality and 2× frame generation.')
    expect(screen.getByTestId('help-card')).toHaveTextContent('PS5 Pro also sets DLSS Quality')
    expect(rowOf('Graphics preset')).not.toHaveTextContent('less than 12 GB')
    expect(stores.settings.config.launch.console).toBe('series-x')
    expect(stores.settings.values).toEqual({
      mirror_quality: 'low',
      picture_preset: 'ps5-pro',
      upscaler: 'dlss',
      upscaler_mode: 'quality',
      frame_generation: '2x',
      frame_generator: 'fsr',
      frame_rate: 'unlimited',
      full_reflections: 'on',
      reflex: 'boost',
    })
    expect(stores.settings.config.launch.dlssPreset).toBe('default')
    await user.click(row().getByRole('radio', { name: 'Series X' }))
    expect(row().getByRole('radio', { name: 'Series X' })).toBeChecked()
    expect(stores.settings.values).toEqual({ mirror_quality: 'low' })
  })

  test('PS5 Pro on an 8 GB card: said to be heavy, and taken all the same', async () => {
    await open({ vramGb: 8 })
    await userEvent.setup().click(within(rowOf('Graphics preset')).getByRole('radio', { name: 'PS5 Pro' }))
    expect(rowOf('Graphics preset')).toHaveTextContent('Your card has less than 12 GB: it may be too heavy.')
    expect(stores.settings.values.picture_preset).toBe('ps5-pro')
  })

  test('a setting the game holds shows nothing above the limit, and says nothing of it', async () => {
    await open({
      bootstrap: (boot) => ({
        ...boot,
        definitions: [...definitions, def('global_illumination_quality', QUALITY, true)],
      }),
      values: { global_illumination_quality: 'ultra' },
      tab: /^Advanced/,
    })
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: /Untested/ }))
    const slider = within(rowOf('Global illumination quality')).getByRole('slider')
    // Saved above the limit by an earlier version: it shows as what the game runs.
    expect(slider).toHaveAttribute('aria-valuetext', 'High')
    // Auto, Low, Medium and High: Ultra is no step of it.
    expect(slider).toHaveAttribute('aria-valuemax', '3')
    slider.focus()
    await user.keyboard('{ArrowRight}')
    expect(slider).toHaveAttribute('aria-valuetext', 'High')
  })

  test('global illumination kept at Ultra shows as High, and the file keeps its line until they are changed', async () => {
    const file: Record<string, string> = { global_illumination_quality: 'ultra' }
    await open({
      bootstrap: (boot) => ({
        ...boot,
        definitions: [...definitions, def('global_illumination_quality', QUALITY, true)],
      }),
      values: file,
      commands: { saveSettings: async (_dir, changes) => ({ ...Object.assign(file, changes) }) },
      tab: /^Advanced/,
    })
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: /Untested/ }))
    const slider = within(rowOf('Global illumination quality')).getByRole('slider')
    expect(slider).toHaveAttribute('aria-valuetext', 'High')
    // Auto, Low, Medium and High.
    expect(slider).toHaveAttribute('aria-valuemax', '3')
    // Another setting is written alone.
    stores.settings.setValue('gamma', '18')
    await stores.settings.flush()
    expect(file).toEqual({ global_illumination_quality: 'ultra', gamma: '18' })
    expect(slider).toHaveAttribute('aria-valuetext', 'High')
    await user.click(slider)
    await user.keyboard('{ArrowLeft}')
    await stores.settings.flush()
    expect(file.global_illumination_quality).toBe('medium')
  })

  test('launch: a select (resolution, through the top-layer list) and the worker count as a number', async () => {
    await open({ tab: /^Display/ })
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    const user = userEvent.setup()
    await user.click(within(rowOf('Resolution')).getByRole('combobox'))
    await user.click(screen.getByRole('option', { name: '2560 × 1440' }))
    expect(setLaunch).toHaveBeenLastCalledWith('resolution', '2560x1440')
    await goTab(/^Advanced/)
    await user.click(within(rowOf('Subrender workers')).getByRole('radio', { name: '7' }))
    expect(setLaunch).toHaveBeenLastCalledWith('subrenderWorkers', 7)
  })

  test('setting: a segmented control writes the definition value, Auto writes default', async () => {
    await open({ tab: /^Display/, values: { frame_rate: '60' } })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const user = userEvent.setup()
    const group = within(rowOf('Frame-rate cap'))
    expect(group.getByRole('radio', { name: '60' })).toBeChecked()
    await user.click(group.getByRole('radio', { name: '30' }))
    expect(setValue).toHaveBeenLastCalledWith('frame_rate', '30')
    await user.click(group.getByRole('radio', { name: 'Auto' }))
    expect(setValue).toHaveBeenLastCalledWith('frame_rate', 'default')
  })

  test('setting: a slider writes on release, not while it moves', async () => {
    await open({ tab: /^Display/, values: { gamma: '20' } })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const slider = within(rowOf('Gamma')).getByRole('slider')
    expect(slider).toHaveValue('20')
    fireEvent.input(slider, { target: { value: '22' } })
    expect(setValue).not.toHaveBeenCalled()
    fireEvent.change(slider, { target: { value: '22' } })
    expect(setValue.mock.calls).toEqual([['gamma', '22']])
  })

  test('steps: the arrows of the keyboard and of the pointer; the known default is one of them', async () => {
    await open()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const user = userEvent.setup()
    const slider = within(rowOf('Sharpening')).getByRole('slider', { name: 'Sharpening' })
    expect(slider).toHaveAttribute('aria-valuetext', 'Off')
    expect(rowOf('Sharpening')).not.toHaveAttribute('data-changed')
    slider.focus()
    await user.keyboard('{ArrowRight}{ArrowRight}')
    expect(setValue.mock.calls).toEqual([
      ['upscaler_sharpening', '0.1'],
      ['upscaler_sharpening', '0.2'],
    ])
    expect(rowOf('Sharpening')).toHaveAttribute('data-changed', 'true')
    await user.click(rowOf('Sharpening').querySelectorAll('button.go')[0]!)
    expect(setValue).toHaveBeenLastCalledWith('upscaler_sharpening', '0.1')
    expect(slider).toHaveFocus()
    await user.keyboard('{Home}')
    // The choice itself, never "default": only a reset takes the line out of the file.
    expect(setValue).toHaveBeenLastCalledWith('upscaler_sharpening', 'off')
    expect(rowOf('Sharpening')).not.toHaveAttribute('data-changed')
  })

  test('steps: the upscaler’s mode goes from the fastest to the sharpest, under the upscaler’s name', async () => {
    await open({ values: { upscaler: 'dlss' } })
    const user = userEvent.setup()
    const slider = within(rowOf('Upscaling mode')).getByRole('slider')
    expect(slider).toHaveAttribute('aria-valuetext', 'DLSS Performance')
    slider.focus()
    await user.keyboard('{ArrowRight}')
    expect(stores.settings.values.upscaler_mode).toBe('balanced')
    await user.keyboard('{End}')
    expect(stores.settings.values.upscaler_mode).toBe('native')
    expect(slider).toHaveAttribute('aria-valuetext', 'DLAA')
    await user.keyboard('{Home}')
    expect(stores.settings.values.upscaler_mode).toBe('ultra performance')
    await user.click(within(rowOf('Upscaler')).getByRole('radio', { name: 'FSR' }))
    expect(slider).toHaveAttribute('aria-valuetext', 'FSR Ultra performance')
  })

  test('steps: from "Auto" the first one goes to what the game does by itself', async () => {
    await open()
    const user = userEvent.setup()
    const slider = within(rowOf('Motion blur limit')).getByRole('slider')
    expect(slider).toHaveAttribute('aria-valuetext', 'Auto')
    slider.focus()
    await user.keyboard('{ArrowRight}')
    expect(stores.settings.values.motion_blur_limit).toBe('16')
  })

  test('gamma: an absent key sits at the title’s 15 (2.40); 0 can be chosen (1.60); the readouts are the title’s formula', async () => {
    await open({ tab: /^Display/ })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const gamma = within(rowOf('Gamma'))
    expect(gamma.getByRole('slider')).toHaveValue('15')
    expect(gamma.getByText('2.40')).toBeInTheDocument()
    expect(rowOf('Gamma')).not.toHaveAttribute('data-changed')
    fireEvent.change(gamma.getByRole('slider'), { target: { value: '0' } })
    expect(setValue).toHaveBeenLastCalledWith('gamma', '0')
    await waitFor(() => expect(gamma.getByText('1.60')).toBeInTheDocument())
    expect(rowOf('Gamma')).toHaveAttribute('data-changed', 'true')
    fireEvent.input(gamma.getByRole('slider'), { target: { value: '12' } })
    expect(gamma.getByText((12 * 0.0533 + 1.6).toFixed(2))).toBeInTheDocument()
    expect(gamma.getByText('2.24')).toBeInTheDocument()
    fireEvent.input(gamma.getByRole('slider'), { target: { value: '30' } })
    expect(gamma.getByText('3.20')).toBeInTheDocument()
  })

  test('path: a folder row picks a folder and hands it to setPath', async () => {
    const pickFolder = vi.fn(async () => 'D:/Games/Leonida')
    await open({ tab: /^Game/, dialogs: { pickFolder } })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    await userEvent.setup().click(within(rowOf('Game folder')).getByRole('button', { name: 'Change' }))
    expect(pickFolder).toHaveBeenCalledTimes(1)
    expect(setPath).toHaveBeenCalledWith('gameDir', 'D:/Games/Leonida')
  })

  test('path: a picker that fails shows an error notice and is not an unhandled rejection', async () => {
    const pickFolder = vi.fn<() => Promise<string | null>>(() => Promise.reject(new Error('dialog broke')))
    await open({ tab: /^Game/, dialogs: { pickFolder } })
    const unhandled = vi.fn()
    process.on('unhandledRejection', unhandled)
    try {
      await userEvent.setup().click(within(rowOf('Game folder')).getByRole('button', { name: /Change|Browse/ }))
      await waitFor(() =>
        expect(stores.notices.items).toContainEqual(
          expect.objectContaining({ tone: 'error', title: 'Could not open the file dialog.', body: 'dialog broke' }),
        ),
      )
      await new Promise((resolve) => setTimeout(resolve, 20))
      expect(unhandled).not.toHaveBeenCalled()
    } finally {
      process.off('unhandledRejection', unhandled)
    }
  })

  test('path: a cancelled picker changes nothing; a refused path shows the backend text under the row', async () => {
    const pickFolder = vi.fn<() => Promise<string | null>>(async () => null)
    await open({
      tab: /^Game/,
      dialogs: { pickFolder },
      commands: {
        checkPath: async () => {
          throw new Error('Folder not found')
        },
      },
    })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.click(within(rowOf('Data folder')).getByRole('button', { name: 'Change' }))
    expect(setPath).not.toHaveBeenCalled()
    pickFolder.mockResolvedValueOnce('Z:/nowhere')
    await user.click(within(rowOf('Data folder')).getByRole('button', { name: 'Change' }))
    expect(await within(rowOf('Data folder')).findByRole('alert')).toHaveTextContent('Folder not found')
  })

  test('path: leonida.exe uses the file picker with its extension; Clear empties an optional path', async () => {
    const pickFiles = vi.fn<(filters: { name: string; extensions: string[] }[]) => Promise<string[]>>(async () => [
      'D:/mandy/leonida.exe',
    ])
    const pickFolder = vi.fn(async () => 'D:/mandy/shader-replace')
    await open({ tab: /^Game/, dialogs: { pickFiles, pickFolder } })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.click(within(rowOf('Mandy core')).getByRole('button', { name: 'Change' }))
    expect(pickFiles).toHaveBeenLastCalledWith([{ name: 'Program (.exe)', extensions: ['exe'] }])
    expect(setPath).toHaveBeenLastCalledWith('leonidaExe', 'D:/mandy/leonida.exe')
    expect(screen.queryByText('Mouse and keyboard bindings', { selector: 'b' })).not.toBeInTheDocument()
    await goTab(/^Advanced/)
    await user.click(within(rowOf('Shader replacements folder')).getByRole('button', { name: /Change|Browse/ }))
    expect(setPath).toHaveBeenLastCalledWith('shaderReplace', 'D:/mandy/shader-replace')
    await waitFor(() =>
      expect(within(rowOf('Shader replacements folder')).getByRole('button', { name: 'Clear' })).toBeInTheDocument(),
    )
    await user.click(within(rowOf('Shader replacements folder')).getByRole('button', { name: 'Clear' }))
    expect(setPath).toHaveBeenLastCalledWith('shaderReplace', '')
  })

  test('path: the custom MFG Unlocker DLL (Advanced) is a launch option checked as a path', async () => {
    const pickFiles = vi.fn<(filters: { name: string; extensions: string[] }[]) => Promise<string[]>>(async () => [
      'D:/tools/winmm.dll',
    ])
    await open({ tab: /^Advanced/, dialogs: { pickFiles } })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    await userEvent.setup().click(within(rowOf('Custom MFG Unlocker DLL')).getByRole('button', { name: 'Browse' }))
    expect(pickFiles).toHaveBeenLastCalledWith([{ name: 'Library (.dll)', extensions: ['dll'] }])
    expect(setPath).toHaveBeenLastCalledWith('mfgUnlocker', 'D:/tools/winmm.dll')
  })

  test('app: the language goes to setLanguage, the theme to setTheme and data-theme, the size to localStorage', async () => {
    await open({ tab: /^Launcher/ })
    const setLanguage = vi.spyOn(stores.settings, 'setLanguage')
    const user = userEvent.setup()
    await user.click(within(rowOf('Language')).getByRole('combobox'))
    await user.click(screen.getByRole('option', { name: 'Français' }))
    expect(setLanguage).toHaveBeenLastCalledWith('fr')
    expect(screen.getByText('Langue', { selector: 'b' })).toBeInTheDocument()
    i18n.setLang('en')

    await user.click(await screen.findByRole('button', { name: 'Ocean' }))
    expect(document.documentElement.dataset.theme).toBe('ocean')
    expect(screen.getByRole('button', { name: 'Ocean' })).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('button', { name: 'Sunset' })).toHaveAttribute('aria-pressed', 'false')

    await user.click(within(rowOf('Interface size')).getByRole('radio', { name: '115%' }))
    expect(localStorage.getItem('mandy.uiScale')).toBe('1.15')
    await user.click(within(rowOf('Interface size')).getByRole('radio', { name: 'Auto' }))
    expect(localStorage.getItem('mandy.uiScale')).toBe('auto')
  })
})

describe('Interface size and the window', () => {
  const size = (w: number, h: number) => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: w })
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: h })
  }
  afterEach(() => size(1024, 768))

  test('a size the window cannot give says what it is limited to, and the hint goes when the window grows', async () => {
    size(1040, 700)
    await open({ tab: /^Launcher/ })
    const user = userEvent.setup()
    await user.click(within(rowOf('Interface size')).getByRole('radio', { name: '115%' }))
    expect(rowOf('Interface size')).toHaveTextContent('Limited to 100% by the window size')
    size(1300, 760)
    window.dispatchEvent(new Event('resize'))
    flushSync()
    expect(rowOf('Interface size')).toHaveTextContent('Limited to 109% by the window size')
    size(1400, 900)
    window.dispatchEvent(new Event('resize'))
    flushSync()
    expect(rowOf('Interface size')).not.toHaveTextContent('Limited to')
  })

  test('a size the window gives in full, and Auto, have no such hint', async () => {
    size(1040, 700)
    await open({ tab: /^Launcher/ })
    const user = userEvent.setup()
    await user.click(within(rowOf('Interface size')).getByRole('radio', { name: '90%' }))
    expect(rowOf('Interface size')).not.toHaveTextContent('Limited to')
    await user.click(within(rowOf('Interface size')).getByRole('radio', { name: 'Auto' }))
    expect(rowOf('Interface size')).not.toHaveTextContent('Limited to')
  })
})

describe('a path can be typed', () => {
  const field = (label: string) => within(rowOf(label)).getByRole('textbox', { name: label })

  test.each(['Game folder', 'Mandy core', 'Data folder', 'Shader cache folder'])(
    'a refused edit of %s shows its reason on the row and keeps PLAY: the saved path is still good',
    async (label) => {
      await open({
        tab: /^Game/,
        commands: {
          checkPath: (_key: string, path: string) =>
            path.endsWith('typo') ? Promise.reject('Not found there (sample).') : Promise.resolve(),
        },
      })
      const user = userEvent.setup()
      await user.clear(field(label))
      await user.type(field(label), 'D:/typo{Enter}')
      await waitFor(() => expect(rowOf(label)).toHaveTextContent('Not found there (sample).'))
      expect(stores.setup.needsSetup).toBe(false)
      await user.click(screen.getByRole('tab', { name: 'Play' }))
      expect(document.querySelector('button.play')).not.toBeNull()
      expect(screen.queryByTestId('first-run')).not.toBeInTheDocument()
    },
  )

  test('typing a path and pressing Enter hands it to setPath once; leaving the field afterwards does not send it again', async () => {
    await open({ tab: /^Game/ })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.clear(field('Game folder'))
    await user.type(field('Game folder'), '  D:/typed/game  {Enter}')
    expect(setPath).toHaveBeenCalledTimes(1)
    expect(setPath).toHaveBeenLastCalledWith('gameDir', 'D:/typed/game')
    await user.tab()
    expect(setPath).toHaveBeenCalledTimes(1)
    await waitFor(() => expect(stores.settings.config.paths.gameDir).toBe('D:/typed/game'))
  })

  test('leaving the field with a changed value sends it; an unchanged one sends nothing', async () => {
    await open({ tab: /^Game/ })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.click(field('Data folder'))
    await user.tab()
    expect(setPath).not.toHaveBeenCalled()
    await user.type(field('Data folder'), '2')
    await user.tab()
    expect(setPath).toHaveBeenCalledWith('dataDir', 'C:\\Example\\Data2')
  })

  test('the check error shows under the row, and the typed text stays to be corrected', async () => {
    await open({
      tab: /^Game/,
      commands: {
        checkPath: async () => {
          throw new Error('Not a folder')
        },
      },
    })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.clear(field('Mandy core'))
    await user.type(field('Mandy core'), 'D:/nope{Enter}')
    expect(await within(rowOf('Mandy core')).findByRole('alert')).toHaveTextContent('Not a folder')
    expect(field('Mandy core')).toHaveValue('D:/nope')
    // a refused path is not sent again by the blur that follows (the stored value did not change)
    await user.tab()
    expect(setPath).toHaveBeenCalledTimes(1)
  })

  test('Escape puts the stored value back and sends nothing', async () => {
    await open({ tab: /^Game/ })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.type(field('Game folder'), 'X')
    expect(field('Game folder')).toHaveValue('C:\\Example\\GameX')
    await user.keyboard('{Escape}')
    expect(field('Game folder')).toHaveValue('C:\\Example\\Game')
    await user.tab()
    expect(setPath).not.toHaveBeenCalled()
  })

  test('Clear on an optional path sends an empty path; a path that cannot be empty has no Clear', async () => {
    await open({ tab: /^Game/ })
    expect(within(rowOf('Game folder')).queryByRole('button', { name: 'Clear' })).not.toBeInTheDocument()
    await goTab(/^Advanced/)
    const setPath = vi.spyOn(stores.settings, 'setPath')
    const user = userEvent.setup()
    await user.clear(field('Shader replacements folder'))
    await user.type(field('Shader replacements folder'), 'D:/repl{Enter}')
    expect(setPath).toHaveBeenLastCalledWith('shaderReplace', 'D:/repl')
    await user.click(await within(rowOf('Shader replacements folder')).findByRole('button', { name: 'Clear' }))
    expect(setPath).toHaveBeenLastCalledWith('shaderReplace', '')
    await waitFor(() => expect(field('Shader replacements folder')).toHaveValue(''))
  })

  test('the custom MFG Unlocker DLL can be typed too', async () => {
    await open({ tab: /^Advanced/ })
    const setPath = vi.spyOn(stores.settings, 'setPath')
    await userEvent.setup().type(field('Custom MFG Unlocker DLL'), 'D:/x/winmm.dll{Enter}')
    expect(setPath).toHaveBeenCalledWith('mfgUnlocker', 'D:/x/winmm.dll')
  })
})

describe('a path and the Saved mark', () => {
  const field = (label: string) => within(rowOf(label)).getByRole('textbox', { name: label })

  test('a path that was kept flashes Saved', async () => {
    await open({ tab: /^Game/, dialogs: { pickFolder: async () => 'D:/Games/Leonida' } })
    await userEvent.setup().click(within(rowOf('Game folder')).getByRole('button', { name: 'Change' }))
    expect(await screen.findByText('Saved')).toBeInTheDocument()
  })

  test('a refused path flashes nothing now and arms nothing for a write nobody here asked for', async () => {
    await open({
      tab: /^Game/,
      dialogs: { pickFolder: async () => 'Z:/nowhere' },
      commands: {
        checkPath: async () => {
          throw new Error('Folder not found')
        },
      },
    })
    await userEvent.setup().click(within(rowOf('Data folder')).getByRole('button', { name: 'Change' }))
    expect(await within(rowOf('Data folder')).findByRole('alert')).toHaveTextContent('Folder not found')
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
    const writes = stores.settings.saves
    stores.settings.setLaunch('dlssPreset', 'K')
    await waitFor(() => expect(stores.settings.saves).toBeGreaterThan(writes))
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
  })

  test('a path typed and then cleared at once ends cleared, whatever order the checks answer in', async () => {
    const asked: { path: string; answer: () => void }[] = []
    let gate = false
    await open({
      tab: /^Advanced/,
      commands: {
        checkPath: (_key, path) =>
          gate ? new Promise<void>((resolve) => asked.push({ path, answer: () => resolve() })) : Promise.resolve(),
      },
    })
    const user = userEvent.setup()
    await user.clear(field('Shader replacements folder'))
    await user.type(field('Shader replacements folder'), 'D:/repl{Enter}')
    await waitFor(() => expect(stores.settings.config.paths.shaderReplace).toBe('D:/repl'))
    const clear = await within(rowOf('Shader replacements folder')).findByRole('button', { name: 'Clear' })
    gate = true
    await user.type(field('Shader replacements folder'), '2')
    // The click blurs the field (which sends the typed path) and then clears.
    await user.click(clear)
    await waitFor(() => expect(asked.length).toBeGreaterThan(0))
    // Answer from the newest to the oldest, until nothing is left to answer.
    for (let i = 0; i < 20; i++) {
      const last = asked.pop()
      if (last) last.answer()
      await new Promise((resolve) => setTimeout(resolve, 5))
    }
    await waitFor(() => expect(stores.settings.config.paths.shaderReplace).toBe(''))
    expect(field('Shader replacements folder')).toHaveValue('')
  })
})

describe('a row that depends on another', () => {
  test('is greyed out with its "off" text instead of its hint, and wakes up again', async () => {
    await open({ values: { motion_blur: 'off' } })
    const limit = rowOf('Motion blur limit')
    expect(limit).toHaveAttribute('data-dimmed', 'true')
    expect(within(limit).getByText('Only when motion blur is on')).toBeInTheDocument()
    expect(within(limit).getByRole('slider', { hidden: true })).toBeInTheDocument()
    expect(rowOf('Motion blur')).not.toHaveAttribute('data-dimmed')
    await userEvent.setup().click(within(rowOf('Motion blur')).getByRole('radio', { name: 'On' }))
    await waitFor(() => expect(rowOf('Motion blur limit')).not.toHaveAttribute('data-dimmed'))
    expect(within(rowOf('Motion blur limit')).queryByText('Only when motion blur is on')).not.toBeInTheDocument()
  })

  test('a changed row carries its marker', async () => {
    await open({ tab: /^Display/, values: { frame_rate: '60' } })
    expect(rowOf('Frame-rate cap')).toHaveAttribute('data-changed', 'true')
    expect(rowOf('Gamma')).not.toHaveAttribute('data-changed')
  })
})

describe('Saved and errors', () => {
  test('the Saved mark shows after a change that was written, not before', async () => {
    await open({ tab: /^Display/ })
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
    await userEvent.setup().click(within(rowOf('HDR')).getByRole('switch'))
    expect(await screen.findByText('Saved')).toBeInTheDocument()
  })

  test('a failed write shows its message and no Saved', async () => {
    await open({
      tab: /^Display/,
      commands: {
        saveConfig: async () => {
          throw new Error('Disk full')
        },
      },
    })
    await userEvent.setup().click(within(rowOf('Display mode')).getByRole('radio', { name: 'Windowed' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Not saved: Disk full')
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
  })
})

describe('Reset tab', () => {
  const button = () => screen.queryByRole('button', { name: 'Reset tab' })

  test('resets the tab through the settings store, and is there only when it has something to reset', async () => {
    await open({ tab: /^Display/, values: { frame_rate: '60' } })
    const resetTab = vi.spyOn(stores.settings, 'resetTab')
    await userEvent.setup().click(button()!)
    expect(resetTab).toHaveBeenCalledWith('display')
    await waitFor(() => expect(rowOf('Frame-rate cap')).not.toHaveAttribute('data-changed'))
    expect(button()).not.toBeInTheDocument()
  })
})

describe('Reset all tabs', () => {
  const button = (name: string) => screen.queryByRole('button', { name })

  test('asks once more, resets every tab, and the undo brings it back', async () => {
    let file: Record<string, string> = { frame_rate: '60', upscaler: 'dlss' }
    const saveSettings = async (_: string, changes: Record<string, string>) => {
      file = Object.fromEntries(Object.entries({ ...file, ...changes }).filter(([, value]) => value !== 'default'))
      return file
    }
    await open({ tab: /^Display/, values: file, commands: { saveSettings } })
    const user = userEvent.setup()
    await user.click(button('Reset all tabs')!)
    expect(stores.settings.values).toMatchObject({ frame_rate: '60' })
    await user.click(button('Click again to reset everything')!)
    await waitFor(() => expect(stores.settings.canUndoReset).toBe(true))
    expect(stores.settings.values).toEqual({})
    expect(button('Reset all tabs')).not.toBeInTheDocument()
    await user.click(button('Undo the reset')!)
    await waitFor(() => expect(stores.settings.values).toEqual({ frame_rate: '60', upscaler: 'dlss' }))
    expect(button('Undo the reset')).not.toBeInTheDocument()
  })

  test('is not there while everything is at its default', async () => {
    await open({ tab: /^Display/ })
    expect(button('Reset all tabs')).not.toBeInTheDocument()
  })
})

describe('names a screen reader can tell apart', () => {
  test('the theme swatches are a group named after the row', async () => {
    await open({ tab: /^Launcher/ })
    expect(within(rowOf('Theme')).getByRole('group', { name: 'Theme' })).toBeInTheDocument()
  })

  test('the profile button says which profile it applies', async () => {
    await open({ tab: /^Game/ })
    expect(
      within(rowOf('NVIDIA driver profile')).getByRole('button', { name: 'Apply NVIDIA driver profile' }),
    ).toBeInTheDocument()
  })
})

describe('the NVIDIA driver profile on other cards', () => {
  test('an NVIDIA card (or one not named yet) can apply it', async () => {
    await open({ tab: /^Game/ })
    expect(within(rowOf('NVIDIA driver profile')).getByRole('button', { name: /^Apply/ })).toBeEnabled()
  })

  test('the greyed button is described by the reason', async () => {
    await open({ tab: /^Game/, gpu: 'AMD Radeon RX 7900 XTX' })
    const button = await waitFor(() => {
      const b = within(rowOf('NVIDIA driver profile')).getByRole('button', { name: /^Apply/ })
      expect(b).toBeDisabled()
      return b
    })
    const target = document.getElementById(button.getAttribute('aria-describedby') ?? '')
    expect(target).toHaveTextContent('Only for NVIDIA graphics cards')
  })

  test('an NVIDIA card has no description on the button', async () => {
    await open({ tab: /^Game/ })
    expect(within(rowOf('NVIDIA driver profile')).getByRole('button', { name: /^Apply/ })).not.toHaveAttribute(
      'aria-describedby',
    )
  })

  test('an AMD card gets a greyed button and the reason, seen without asking', async () => {
    await open({ tab: /^Game/, gpu: 'AMD Radeon RX 7900 XTX' })
    const profile = rowOf('NVIDIA driver profile')
    await waitFor(() => expect(within(profile).getByRole('button', { name: /^Apply/ })).toBeDisabled())
    expect(within(profile).getByText('Only for NVIDIA graphics cards')).toBeInTheDocument()
  })
})

describe('Display mode and HDR', () => {
  const lastSaved = () => (handle.calls.saveConfig ?? []).at(-1)?.[0] as Config | undefined

  test('sit on Display at Game default, unchanged, with their help', async () => {
    await open({ tab: /^Display/ })
    expect(within(rowOf('Display mode')).getByRole('radio', { name: 'Game default' })).toBeChecked()
    expect(within(rowOf('HDR')).getByRole('switch')).not.toBeChecked()
    for (const label of ['Display mode', 'HDR']) expect(rowOf(label)).not.toHaveAttribute('data-changed')
    // The first row is the topic of the help card.
    expect(
      within(screen.getByTestId('help-card')).getByText(
        '“Game default” keeps the choice you make in the game (F1 or Alt+Enter). “Borderless” or “Windowed” here always wins over it. Applies at the next start.',
      ),
    ).toBeInTheDocument()
  })

  test('a choice is written: the display mode in config.json, HDR in settings.ini as F1 does; HDR back to Off is no longer marked', async () => {
    await open({ tab: /^Display/ })
    const user = userEvent.setup()
    await user.click(within(rowOf('Display mode')).getByRole('radio', { name: 'Windowed' }))
    await user.click(within(rowOf('HDR')).getByRole('switch'))
    await stores.settings.flush()
    expect(lastSaved()?.launch.displayMode).toBe('windowed')
    expect(stores.settings.values.hdr).toBe('on')
    expect(rowOf('Display mode')).toHaveAttribute('data-changed', 'true')
    expect(rowOf('HDR')).toHaveAttribute('data-changed', 'true')
    await user.click(within(rowOf('Display mode')).getByRole('radio', { name: 'Borderless' }))
    await user.click(within(rowOf('HDR')).getByRole('switch'))
    await stores.settings.flush()
    expect(lastSaved()?.launch.displayMode).toBe('borderless')
    expect(rowOf('HDR')).not.toHaveAttribute('data-changed')
  })
})

describe('the MFG Unlocker row', () => {
  test('turning it on selects DLSS frame generation (2x when it was off); it is usable with frame generation off', async () => {
    await open({ tab: /^Image/, values: { frame_generation: 'off', frame_generator: 'fsr' } })
    const toggle = within(rowOf('MFG Unlocker')).getByRole('switch')
    expect(toggle).not.toBeChecked()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(toggle)
    expect(setLaunch.mock.calls).toEqual([['useMfgUnlocker', true]])
    expect(setValue.mock.calls).toEqual([
      ['frame_generator', 'dlss'],
      ['frame_generation', '2x'],
    ])
    expect(within(rowOf('Frame generation')).getByRole('radio', { name: '2×' })).toBeChecked()
  })

  test('turning it off turns DLSS frame generation off', async () => {
    await open({ tab: /^Image/, values: { frame_generation: '3x', frame_generator: 'dlss' } })
    stores.settings.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(within(rowOf('MFG Unlocker')).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue.mock.calls).toEqual([['frame_generation', 'off']])
    expect(within(rowOf('Frame generation')).getByRole('radio', { name: 'Off' })).toBeChecked()
  })

  test('turning it off leaves FSR frame generation alone', async () => {
    await open({ tab: /^Image/, values: { frame_generation: '3x', frame_generator: 'fsr' } })
    stores.settings.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(within(rowOf('MFG Unlocker')).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue).not.toHaveBeenCalled()
  })
})

describe('the frame generation stack', () => {
  test('the Upscaler and Generator rows offer every choice settings.rs defines, DittoSR with its file there', async () => {
    await open({ tab: /^Image/, values: { frame_generation: '2x' }, commands: { dittoFound: async () => true } })
    await waitFor(() => expect(stores.ditto.current).toBe(true))
    const choices = (label: string) =>
      within(rowOf(label))
        .getAllByRole('radio')
        .map((radio) => radio.textContent?.trim())
    expect(choices('Upscaler')).toEqual(['Auto', 'Off', 'DLSS', 'FSR', 'DittoSR'])
    expect(choices('Generator')).toEqual(['Auto', 'DLSS', 'FSR', 'MVFG', 'DittoSR'])
    await userEvent.setup().click(within(rowOf('Generator')).getByRole('radio', { name: 'MVFG' }))
    expect(stores.settings.values.frame_generator).toBe('mvfg')
  })
})

describe('the profiles', () => {
  const profile = (id: string) => document.querySelector<HTMLButtonElement>(`[data-profile='${id}']`)!
  const pressed = () =>
    [...document.querySelectorAll('[data-profile][aria-pressed="true"]')].map((b) => b.getAttribute('data-profile'))
  const RTX_4070_LAPTOP = { gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU', vramGb: 8 }

  test('each says what it sets on this card: DLSS and lower textures on an 8 GB RTX', async () => {
    await open(RTX_4070_LAPTOP)
    const says = (id: string) => [...profile(id).querySelectorAll('.name, .line')].map((e) => e.textContent?.trim())
    expect(says('performance')).toEqual(['Performance', 'Series S', 'DLSS Quality'])
    expect(says('balanced')).toEqual(['Balanced', 'Series X · textures −1', 'DLSS Quality'])
    expect(says('quality')).toEqual(['Quality', 'PS5 Pro · textures −1', 'DLSS Quality'])
    expect(says('ultra')).toEqual(['Ultra', 'PS5 Pro · textures −1', 'DLAA'])
  })

  test('FSR and full textures on a 24 GB Radeon', async () => {
    await open({ gpu: 'AMD Radeon RX 7900 XTX', vramGb: 24 })
    expect(profile('balanced')).toHaveTextContent('Series X')
    expect(profile('balanced')).toHaveTextContent('FSR Quality')
    expect(profile('balanced')).not.toHaveTextContent('textures')
    expect(profile('ultra')).toHaveTextContent('FSR Native')
  })

  test.each([
    ['NVIDIA GeForce RTX 3050', 6, 'performance', 'RTX 3050'],
    ['NVIDIA GeForce RTX 4070 Laptop GPU', 8, 'performance', 'RTX 4070 Laptop'],
    ['NVIDIA GeForce RTX 3080', 10, 'performance', 'RTX 3080'],
    ['NVIDIA GeForce GTX 1080 Ti', 11, 'balanced', 'GTX 1080 Ti'],
    ['AMD Radeon RX 7900 XTX', 24, 'balanced', 'RX 7900 XTX'],
  ])('%s with %s GB: %s is recommended, and said under the title', async (gpu, vramGb, id, card) => {
    await open({ gpu, vramGb })
    const marked = [...document.querySelectorAll('[data-profile] .advised')].map((e) =>
      e.closest('[data-profile]')?.getAttribute('data-profile'),
    )
    expect(marked).toEqual([id])
    const name = id === 'performance' ? 'Performance' : 'Balanced'
    expect(screen.getByText(`Recommended for this PC: ${name} (${card})`)).toBeInTheDocument()
  })

  test('nothing is recommended for a card that is not known', async () => {
    await open({
      commands: { hardwareInfo: async () => ({ gpu: null, vramBytes: null, logicalCores: 16, os: 'Windows 11' }) },
    })
    expect(screen.queryByText('Recommended')).not.toBeInTheDocument()
    expect(screen.getByText('Choose a profile, then change what you like')).toBeInTheDocument()
    expect(screen.queryByText(/Recommended for this PC/)).not.toBeInTheDocument()
  })

  test('a click applies it and nothing else, Undo takes it back, and Custom keeps the player’s own', async () => {
    const own = {
      upscaler: 'fsr',
      upscaler_mode: 'performance',
      frame_generation: '3x',
      frame_generator: 'fsr',
      frame_rate: '40',
      gamma: '18',
    }
    await open({ ...RTX_4070_LAPTOP, values: own })
    stores.settings.setLaunch('resolution', '1920x1080')
    const user = userEvent.setup()
    expect(pressed()).toEqual(['custom'])

    await user.click(profile('quality'))
    expect(pressed()).toEqual(['quality'])
    expect(stores.settings.values).toMatchObject({
      ...own,
      picture_preset: 'ps5-pro',
      upscaler: 'dlss',
      upscaler_mode: 'quality',
      texture_detail: '1 level down',
    })
    expect(stores.settings.config.launch).toMatchObject({ console: 'series-x', resolution: '1920x1080' })
    expect(screen.getByText('Quality profile applied.')).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: 'Undo' }))
    expect(pressed()).toEqual(['custom'])
    expect(stores.settings.values).toMatchObject(own)
    expect(stores.settings.values.picture_preset ?? 'default').toBe('default')
    expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument()

    // From one profile to another, the player's own stay aside; Custom puts them back as they were.
    await user.click(profile('ultra'))
    await user.click(profile('performance'))
    expect(stores.settings.values.upscaler_mode).toBe('quality')
    expect(stores.settings.values.texture_detail ?? 'default').toBe('default')
    await user.click(profile('custom'))
    expect(pressed()).toEqual(['custom'])
    expect(stores.settings.values).toMatchObject(own)
    expect(screen.getByText('Your own choices are back.')).toBeInTheDocument()
    await stores.settings.flush()
    expect((handle.calls.saveConfig!.at(-1)![0] as Config).ownSettings).toMatchObject({ upscaler: 'fsr' })
  })

  test('while a profile is on, the Custom card shows the mix it puts back, without applying it', async () => {
    await open({
      ...RTX_4070_LAPTOP,
      values: { upscaler: 'fsr', upscaler_mode: 'balanced', texture_detail: '2 levels down' },
    })
    const user = userEvent.setup()
    expect(profile('custom')).toHaveTextContent('Your current choices')
    await user.click(profile('ultra'))
    expect(profile('custom')).toHaveTextContent(/Put back.*textures −2.*FSR Balanced/)
    expect(stores.settings.values.upscaler_mode).not.toBe('balanced')
    await user.click(profile('custom'))
    expect(stores.settings.values).toMatchObject({ upscaler: 'fsr', upscaler_mode: 'balanced' })
    expect(profile('custom')).toHaveTextContent('Your current choices')
  })

  test('a setting of the profile changed by hand makes it Custom; one it does not set leaves it', async () => {
    await open(RTX_4070_LAPTOP)
    const user = userEvent.setup()
    await user.click(profile('performance'))
    await user.click(within(rowOf('Frame generation')).getByRole('radio', { name: '2×' }))
    expect(pressed()).toEqual(['performance'])
    await user.click(within(rowOf('Upscaler')).getByRole('radio', { name: 'FSR' }))
    expect(pressed()).toEqual(['custom'])
  })

  test('Custom has nothing to put back before a change of the player’s', async () => {
    await open({
      ...RTX_4070_LAPTOP,
      values: { upscaler: 'dlss', upscaler_mode: 'quality' },
      bootstrap: (boot) => ({
        ...boot,
        definitions,
        config: { ...boot.config, launch: { ...boot.config.launch, console: 'series-s' } },
      }),
    })
    expect(pressed()).toEqual(['performance'])
    expect(profile('custom')).toBeDisabled()
    expect(profile('custom')).toHaveTextContent('Your own choices will go here')
  })
})

describe('the time played', () => {
  const button = (name: string) => within(rowOf('Time played')).getByRole('button', { name })

  test('is shown in hours and minutes, and reset only once asked twice; the config is not touched', async () => {
    await open({ tab: /^Launcher/ })
    const user = userEvent.setup()
    expect(await within(rowOf('Time played')).findByText('14 hr 32 min')).toBeInTheDocument()
    const saved = handle.calls.saveConfig?.length ?? 0
    await user.click(button('Reset'))
    expect(handle.calls.resetPlaytime ?? []).toHaveLength(0)
    await user.click(button('Reset it to zero?'))
    expect(handle.calls.resetPlaytime).toHaveLength(1)
    expect(await within(rowOf('Time played')).findByText('Nothing yet')).toBeInTheDocument()
    expect(within(rowOf('Time played')).queryByRole('button')).toBeNull()
    expect(handle.calls.saveConfig?.length ?? 0).toBe(saved)
  })
})

describe('the help card', () => {
  const card = () => screen.getByTestId('help-card')

  test('says what the row under the focus does, its default, and puts it back', async () => {
    await open({
      gpu: 'NVIDIA GeForce RTX 4070',
      vramGb: 12,
      values: { upscaler: 'dlss', upscaler_mode: 'quality' },
    })
    // The first row until another is chosen.
    expect(within(card()).getByRole('heading')).toHaveTextContent('Graphics preset')
    stores.settings.setLaunch('resolution', '2560x1440')
    const user = userEvent.setup()
    within(rowOf('Upscaling mode')).getByRole('slider').focus()
    flushSync()
    expect(within(card()).getByRole('heading')).toHaveTextContent('Upscaling mode')
    expect(card()).toHaveTextContent('To the right, sharper; to the left, faster')
    const fact = (name: string) => within(card()).getByText(name, { selector: 'dt' }).nextElementSibling?.textContent
    expect(fact('Rendered at')).toBe('1712 × 960')
    expect(fact('Default')).toBe('DLSS Performance')
    await user.click(within(card()).getByRole('button', { name: 'Back to default' }))
    expect(stores.settings.values.upscaler_mode ?? 'default').toBe('default')
    expect(within(card()).queryByRole('button', { name: 'Back to default' })).not.toBeInTheDocument()
  })

  test('a row the pointer rests on is the topic, one it only passes over is not', async () => {
    await open()
    vi.useFakeTimers()
    fireEvent.pointerEnter(rowOf('Upscaler'))
    fireEvent.pointerLeave(rowOf('Upscaler'))
    fireEvent.pointerEnter(rowOf('Texture detail'))
    flushSync()
    expect(within(card()).getByRole('heading')).toHaveTextContent('Graphics preset')
    vi.advanceTimersByTime(500)
    flushSync()
    expect(within(card()).getByRole('heading')).toHaveTextContent('Texture detail')
  })

  test('a screen reader has each row’s help on the row, and the keyboard its way back to the default', async () => {
    await open({ values: { reflex: 'boost' } })
    const row = rowOf('NVIDIA Reflex')
    expect(row).toHaveAccessibleDescription('Less input delay, most useful with frame generation')
    await userEvent.setup().click(within(row).getByRole('button', { name: 'Back to default NVIDIA Reflex' }))
    expect(stores.settings.values.reflex ?? 'default').toBe('default')
    expect(within(rowOf('NVIDIA Reflex')).queryByRole('button', { name: /Back to default/ })).not.toBeInTheDocument()
  })

  const advised = (label: string): string | null => {
    fireEvent.pointerDown(rowOf(label))
    flushSync()
    const term = within(card()).queryByText('Recommended', { selector: 'dt' })
    return term?.nextElementSibling?.textContent ?? null
  }

  test('says what is recommended for this card, only where something else is set', async () => {
    await open({
      gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
      vramGb: 8,
      values: { upscaler: 'dlss', upscaler_mode: 'performance' },
    })
    expect(advised('Graphics preset')).toBe('Series S')
    expect(advised('Upscaling mode')).toBe('DLSS Quality')
    expect(advised('Texture detail')).toBeNull()
    // As advised already, or by itself; frame generation is advised from 10 GB on.
    expect(advised('Upscaler')).toBeNull()
    expect(advised('NVIDIA Reflex')).toBeNull()
    expect(advised('Frame generation')).toBeNull()
    await goTab(/^Display/)
    expect(advised('Resolution')).toBeNull()
    stores.settings.setLaunch('resolution', '3840x2160')
    expect(advised('Resolution')).toBe('1920 × 1080')
  })

  test('frame generation 2× is recommended on an RTX 40 with 12 GB', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 4070', vramGb: 12 })
    expect(advised('Frame generation')).toBe('2×')
  })
})

describe('the video memory card', () => {
  const card = () => screen.getByTestId('memory-card')
  const measured = {
    gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
    driver: '1',
    usedMb: 7609,
    budgetMb: 6848,
    samples: 200,
    over: 60,
    at: 1,
    settings: { console: 'series-x', resolution: 'default', upscaler: 'dlss', upscaler_mode: 'quality' },
  }
  const openWith = (videoMemory: object | null) =>
    open({
      gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
      vramGb: 8,
      values: { upscaler: 'dlss', upscaler_mode: 'quality' },
      commands: { launcherStats: async () => ({ videoMemory, preparedFor: null }) as never },
      bootstrap: (boot) => ({
        ...boot,
        definitions,
        config: { ...boot.config, launch: { ...boot.config.launch, console: 'series-x', resolution: 'default' } },
      }),
    })

  test('without a game, no number', async () => {
    await openWith(null)
    await waitFor(() => expect(card()).toHaveTextContent('Play once and it is measured here'))
    expect(card().textContent).not.toMatch(/\d/)
  })

  test('the last game’s figures, for this card and these settings only', async () => {
    await openWith({ ...measured, usedMb: 5600, over: 0 })
    await waitFor(() => expect(card()).toHaveTextContent('5.5 / 6.7 GB'))
    expect(card()).toHaveTextContent('Measured in your last game')
    expect(within(card()).queryByRole('button')).not.toBeInTheDocument()
    await userEvent.setup().click(within(rowOf('Graphics preset')).getByRole('radio', { name: 'Series S' }))
    expect(card()).toHaveTextContent('Your settings have changed since')
    expect(card().textContent).not.toMatch(/\d/)
  })

  test('over: one setting to lower, at a click only, with a way back', async () => {
    await openWith(measured)
    const lower = await screen.findByRole('button', { name: 'Lower textures (−1 level)' })
    expect(card()).toHaveTextContent('Your last game asked for more than there is.')
    expect(stores.settings.values.texture_detail).toBeUndefined()
    const user = userEvent.setup()
    await user.click(lower)
    expect(stores.settings.values).toEqual({
      upscaler: 'dlss',
      upscaler_mode: 'quality',
      texture_detail: '1 level down',
    })
    expect(card()).toHaveTextContent('Your next game will show if it is enough.')
    await user.click(within(card()).getByRole('button', { name: 'Undo' }))
    expect(stores.settings.values.texture_detail ?? 'default').toBe('default')
    expect(within(card()).getByRole('button', { name: 'Lower textures (−1 level)' })).toBeInTheDocument()
  })
})

describe('the count of the games', () => {
  test('a launcher built without any address says that it does not look for updates, and one with them says nothing', async () => {
    const sentence = /^This Mandy was built without the team’s addresses: it does not look for updates/
    await open({ tab: /^Launcher/, bootstrap: (boot) => ({ ...boot, knowsPlaces: false }) })
    expect(within(rowOf('Install from a file')).getByText(sentence)).toBeInTheDocument()
    cleanup()
    await open({ tab: /^Launcher/ })
    expect(screen.queryByText(sentence)).not.toBeInTheDocument()
  })

  test('is shown by a launcher that has a relay, on, and saved when turned off', async () => {
    await open({ tab: /^Launcher/, bootstrap: (boot) => ({ ...boot, definitions, liveCount: true }) })
    const toggle = within(rowOf('Count me as a player')).getByRole('switch')
    expect(toggle).toBeChecked()
    fireEvent.pointerDown(rowOf('Count me as a player'))
    flushSync()
    expect(screen.getByTestId('help-card')).toHaveTextContent('No name, nothing about your PC')
    expect(screen.getByTestId('help-card')).toHaveTextContent('counted once, anonymously, then nothing more is sent')
    await userEvent.setup().click(toggle)
    expect(toggle).not.toBeChecked()
    await stores.settings.flush()
    expect((handle.calls.saveConfig!.at(-1)![0] as Config).countPlays).toBe(false)
  })

  test('is not there without one, nor found by a search', async () => {
    await open({ tab: /^Launcher/ })
    expect(screen.queryByText('Count me as a player')).not.toBeInTheDocument()
    await userEvent.setup().type(screen.getByRole('searchbox', { name: 'Search settings' }), 'count my')
    expect(screen.queryByText('Count me as a player')).not.toBeInTheDocument()
  })
})

describe('XeFG (Intel XeSS frame generation)', () => {
  const withXefg = definitions.map((d) => (d.key === 'frame_generator' ? { ...d, choices: [...d.choices, 'xefg'] } : d))
  const xess = {
    id: 'xess',
    title: 'Intel XeSS Frame Generation 3.0.2',
    detail: '',
    folder: 'xess',
    status: 'Missing' as const,
    missing: [],
    mismatched: [],
    onRequest: true,
    license: 'xess-license',
  }
  const openXefg = (values: Record<string, string>, gpu = 'NVIDIA GeForce RTX 4070 Laptop GPU') =>
    open({
      tab: /^Image/,
      gpu,
      values,
      commands: {
        runtimeStatus: async () => [xess],
        installRuntimes: async () => [{ ...xess, status: 'Verified' as const }],
      },
      bootstrap: (boot) => ({ ...boot, definitions: withXefg }),
    })

  test('is a generator choice; its DLLs are offered with Intel’s licence, and only fetched when asked', async () => {
    await openXefg({ frame_generation: '2x', frame_generator: 'xefg' })
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(within(rowOf('Generator')).getByRole('radio', { name: 'XeFG' })).toHaveAttribute('aria-checked', 'true')
    expect(
      await screen.findByText(/Install the Intel XeSS Frame Generation component to use this setting\./),
    ).toBeInTheDocument()
    // Nothing installed it by itself at start.
    expect(handle.calls.installRuntimes ?? []).toHaveLength(0)
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: "Intel's licence" }))
    await waitFor(() => expect(handle.calls.openLink).toEqual([['xess-license']]))
    await user.click(screen.getByRole('button', { name: 'Install Intel XeSS Frame Generation' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    expect(handle.calls.installRuntimes![0]![1]).toBe('xess')
  })

  test('XeSS as the upscaler: Intel’s own file is offered alone, with its licence, and only fetched when asked', async () => {
    const xessSr = { ...xess, id: 'xess-sr', title: 'Intel XeSS Super Resolution 3.0.2' }
    await open({
      tab: /^Image/,
      gpu: 'AMD Radeon RX 7900 XTX',
      values: { upscaler: 'xess' },
      commands: {
        runtimeStatus: async () => [xess, xessSr],
        installRuntimes: async () => [xess, { ...xessSr, status: 'Verified' as const }],
      },
      bootstrap: (boot) => ({
        ...boot,
        definitions: definitions.map((d) => (d.key === 'upscaler' ? { ...d, choices: [...d.choices, 'xess'] } : d)),
      }),
    })
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(within(rowOf('Upscaler')).getByRole('radio', { name: 'XeSS' })).toHaveAttribute('aria-checked', 'true')
    expect(
      await screen.findByText(/Install the Intel XeSS \(upscaler\) component to use this setting\./),
    ).toBeInTheDocument()
    // Nothing installed it by itself at start, and frame generation's files are not asked for.
    expect(handle.calls.installRuntimes ?? []).toHaveLength(0)
    expect(screen.queryByTestId('xess-callout')).not.toBeInTheDocument()
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'Install Intel XeSS (upscaler)' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    expect(handle.calls.installRuntimes![0]![1]).toBe('xess-sr')
    await waitFor(() => expect(screen.queryByTestId('xess-sr-callout')).not.toBeInTheDocument())
  })

  test('no callout with another generator or frame generation off', async () => {
    await openXefg({ frame_generation: 'off', frame_generator: 'xefg' })
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(screen.queryByText(/Intel XeSS Frame Generation runtime/)).not.toBeInTheDocument()
  })

  test('off an Intel card: 3× and up are not offered, the row says why, and picking XeFG brings 4× to 2×', async () => {
    await openXefg({ frame_generation: '4x', frame_generator: 'dlss' })
    const user = userEvent.setup()
    await user.click(within(rowOf('Generator')).getByRole('radio', { name: 'XeFG' }))
    await waitFor(() => expect(stores.settings.values.frame_generation).toBe('2x'))
    const row = rowOf('Frame generation')
    expect(within(row).getByRole('radio', { name: '3×' })).toBeDisabled()
    expect(within(row).getByRole('radio', { name: '4×' })).toBeDisabled()
    expect(within(row).getByRole('radio', { name: '2×' })).not.toBeDisabled()
    expect(within(row).getByText(/runs at 2× on NVIDIA and AMD cards/)).toBeInTheDocument()
  })

  test('on an Intel card every multiple is offered', async () => {
    await openXefg({ frame_generation: '4x', frame_generator: 'xefg' }, 'Intel(R) Arc(TM) B580 Graphics')
    const row = rowOf('Frame generation')
    expect(within(row).getByRole('radio', { name: '4×' })).not.toBeDisabled()
    expect(stores.settings.values.frame_generation).toBe('4x')
  })
})

describe('NVIDIA Streamline for DLSS frame generation', () => {
  const streamline = (status: 'Missing' | 'Verified') => ({
    id: 'streamline',
    title: 'NVIDIA Streamline 2.14.16',
    detail: '',
    folder: 'streamline',
    status,
    missing: [],
    mismatched: [],
    // (Not installed by itself here, so that the callout is seen.)
    onRequest: true,
  })
  const openWith = (values: Record<string, string>, gpu: string) =>
    open({
      tab: /^Image/,
      gpu,
      values,
      commands: {
        runtimeStatus: async () => [streamline('Missing')],
        installRuntimes: async () => [streamline('Verified')],
      },
    })

  test('missing on an RTX 40 with frame generation on: it is said, and installed from there', async () => {
    await openWith({ frame_generation: '2x' }, 'NVIDIA GeForce RTX 4070 Laptop GPU')
    const callout = await screen.findByTestId('streamline-callout')
    await userEvent.setup().click(within(callout).getByRole('button', { name: 'Install NVIDIA Streamline' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    expect(handle.calls.installRuntimes![0]![1]).toBe('streamline')
    await waitFor(() => expect(screen.queryByTestId('streamline-callout')).not.toBeInTheDocument())
  })

  test('nothing is said with frame generation off', async () => {
    await openWith({ frame_generation: 'off' }, 'NVIDIA GeForce RTX 4070 Laptop GPU')
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(screen.queryByTestId('streamline-callout')).not.toBeInTheDocument()
  })
})

describe('DittoSR and its file', () => {
  const openWith = (found: boolean, values: Record<string, string> = {}) =>
    open({ tab: /^Image/, values: { frame_generation: '2x', ...values }, commands: { dittoFound: async () => found } })
  const names = (label: string) =>
    within(rowOf(label))
      .getAllByRole('radio')
      .map((radio) => radio.textContent?.trim())

  test('is not offered while its file is not there', async () => {
    await openWith(false)
    await waitFor(() => expect(stores.ditto.current).toBe(false))
    expect(names('Upscaler')).toEqual(['Auto', 'Off', 'DLSS', 'FSR'])
    expect(names('Generator')).not.toContain('DittoSR')
    expect(screen.queryByText(/DittoSR's files are not there/)).not.toBeInTheDocument()
  })

  test('is offered once it is there', async () => {
    await openWith(true)
    await waitFor(() => expect(names('Upscaler')).toContain('DittoSR'))
    expect(names('Generator')).toContain('DittoSR')
  })

  test('stays on view for who has chosen it, with what the game does without it', async () => {
    await openWith(false, { upscaler: 'dittosr', frame_generator: 'ditto' })
    await waitFor(() =>
      expect(within(rowOf('Upscaler')).getByText(/uses its own upscaler instead/)).toBeInTheDocument(),
    )
    expect(within(rowOf('Upscaler')).getByRole('radio', { name: 'DittoSR' })).toBeChecked()
    expect(within(rowOf('Generator')).getByText(/no frames are generated/)).toBeInTheDocument()
    // Another one picked: it goes, and its sentence with it.
    await userEvent.setup().click(within(rowOf('Upscaler')).getByRole('radio', { name: 'FSR' }))
    await waitFor(() => expect(names('Upscaler')).not.toContain('DittoSR'))
    expect(within(rowOf('Upscaler')).queryByText(/DittoSR's files/)).not.toBeInTheDocument()
  })
})

describe('the file of DLSS Ray Reconstruction', () => {
  const rr = (status: 'Missing' | 'Verified') => ({
    id: 'dlss-rr',
    title: 'NVIDIA DLSS Ray Reconstruction 310.9.16',
    detail: '',
    folder: 'dlss',
    status,
    missing: [],
    mismatched: [],
    // (Not installed by itself here, as if its install at the start had failed.)
    onRequest: true,
  })
  const openWith = (values: Record<string, string>, gpu: string) =>
    open({
      tab: /^Image/,
      gpu,
      values,
      commands: { runtimeStatus: async () => [rr('Missing')], installRuntimes: async () => [rr('Verified')] },
    })

  test('missing with Ray Reconstruction on: it is said, and installed from there', async () => {
    await openWith({ dlss_rr: 'on' }, 'NVIDIA GeForce RTX 3060')
    const callout = await screen.findByTestId('dlss-rr-callout')
    expect(callout).toHaveTextContent('Install the NVIDIA DLSS Ray Reconstruction component to use this setting.')
    await userEvent
      .setup()
      .click(within(callout).getByRole('button', { name: 'Install NVIDIA DLSS Ray Reconstruction' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    expect(handle.calls.installRuntimes![0]![1]).toBe('dlss-rr')
    await waitFor(() => expect(screen.queryByTestId('dlss-rr-callout')).not.toBeInTheDocument())
  })

  test.each([
    ['off, on an RTX', { dlss_rr: 'off' }, 'NVIDIA GeForce RTX 3060'],
    ['on, on a GTX', { dlss_rr: 'on' }, 'NVIDIA GeForce GTX 1650'],
    ['on, on an AMD card', { dlss_rr: 'on' }, 'AMD Radeon RX 7900 XTX'],
  ])('nothing is said with it %s', async (_, values, gpu) => {
    await openWith(values, gpu)
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(screen.queryByTestId('dlss-rr-callout')).not.toBeInTheDocument()
  })
})

describe('DLSS 5 (Neural Rendering)', () => {
  const nr = (status: 'Missing' | 'Installed' | 'Verified') => ({
    id: 'dlss-nr',
    title: 'NVIDIA DLSS 5 Neural Rendering',
    detail: '',
    folder: 'dlssnr',
    status,
    missing: status === 'Missing' ? ['nvngx_dlssnr.dll'] : [],
    mismatched: status === 'Installed' ? ['nvngx_dlssnr.dll'] : [],
    onRequest: true,
    license: null,
  })
  const openNr = (gpu: string, status: 'Missing' | 'Installed' | 'Verified' = 'Missing', values = {}) =>
    open({
      tab: /^Image/,
      gpu,
      values,
      commands: {
        runtimeStatus: async () => [nr(status)],
        installRuntimes: async () => [nr('Verified')],
        removeRuntime: async () => [nr('Missing')],
      },
    })

  test.each(['NVIDIA GeForce GTX 1080 Ti', 'AMD Radeon RX 7900 XTX'])(
    'hidden on a card that is not a GeForce RTX 20 to 50 (%s)',
    async (gpu) => {
      await openNr(gpu)
      await waitFor(() => expect(stores.runtimes.checked).toBe(true))
      expect(screen.getByRole('heading', { name: 'Smoothness' })).toBeInTheDocument()
      expect(screen.queryByTestId('dlss-nr-section')).not.toBeInTheDocument()
      expect(screen.queryByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })).not.toBeInTheDocument()
    },
  )

  const compat = (status: 'Missing' | 'Installed' | 'Verified') => ({
    ...nr(status),
    id: 'dlss-nr-compat',
    title: 'DLSS 5 Neural Rendering, compatibility build (unsigned, third-party, experimental, RTX 20/30/40)',
    folder: 'dlss-nr-compat',
  })
  const openCompat = (gpu: string, status: 'Missing' | 'Installed' | 'Verified' = 'Missing') =>
    open({
      tab: /^Image/,
      gpu,
      values: {},
      commands: {
        runtimeStatus: async () => [nr('Missing'), compat(status)],
        installRuntimes: async () => [nr('Missing'), compat('Verified')],
        removeRuntime: async () => [nr('Missing'), compat('Missing')],
      },
    })

  test.each(['NVIDIA GeForce RTX 4070 Laptop GPU', 'NVIDIA GeForce RTX 3090', 'NVIDIA GeForce RTX 2080 Ti'])(
    'on an RTX 20, 30 or 40 (%s): the compatibility build, said unsigned, third-party and experimental, on a click only',
    async (gpu) => {
      await openCompat(gpu)
      const section = await screen.findByTestId('dlss-nr-section')
      expect(within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })).not.toBeChecked()
      expect(within(section).getByText(/unsigned, made by a third party and experimental/)).toBeInTheDocument()
      expect(
        within(section).getByText(/^Unsigned, third-party, experimental: NVIDIA did not sign this build/),
      ).toBeInTheDocument()
      expect(within(section).queryByTestId('dlss-nr-callout')).not.toBeInTheDocument()
      expect(within(section).queryByRole('button', { name: "NVIDIA's release" })).not.toBeInTheDocument()
      await waitFor(() => expect(stores.runtimes.checked).toBe(true))
      expect(handle.calls.installRuntimes ?? []).toHaveLength(0)
      const user = userEvent.setup()
      await user.click(within(section).getByRole('button', { name: 'Download the compatibility build (192 MB)' }))
      await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
      expect(handle.calls.installRuntimes![0]![1]).toBe('dlss-nr-compat')
      await waitFor(() =>
        expect(
          within(section).getByText('The compatibility build is installed and its SHA-256 verified.'),
        ).toBeInTheDocument(),
      )
      await user.click(within(section).getByRole('button', { name: 'Remove' }))
      await waitFor(() => expect(handle.calls.removeRuntime).toEqual([[expect.any(String), 'dlss-nr-compat']]))
    },
  )

  test('offered on an RTX 50, off by default, with its cost and no download until the click', async () => {
    await openNr('NVIDIA GeForce RTX 5090')
    const section = await screen.findByTestId('dlss-nr-section')
    expect(within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })).not.toBeChecked()
    expect(stores.settings.values.neural_rendering).toBeUndefined()
    expect(within(section).getByText(/Can also be switched in game, in the F1 menu\.$/)).toBeInTheDocument()
    expect(within(section).getByText(/About 3\.4 ms per frame on an RTX 5090 in 4K/)).toBeInTheDocument()
    expect(
      within(section).getByText(/about −10 fps there \(55\.4 → 45\.8\) and −9\.5 fps on an RTX 5070 Ti/),
    ).toBeInTheDocument()
    expect(within(section).getByText(/About 1 GB of graphics memory/)).toBeInTheDocument()
    // Only a switch: no strength to choose.
    expect(within(section).queryByRole('radio')).not.toBeInTheDocument()
    expect(within(section).queryByText(/Strong/)).not.toBeInTheDocument()
    expect(within(section).getByText(/Not tested with frame generation yet/)).toBeInTheDocument()
    expect(within(section).getByText(/188 MB to download, 254 MB kept/)).toBeInTheDocument()
    expect(
      within(section).getByText(/taken from NVIDIA's RTX Remix 1\.6\.1 release; we do not redistribute it/),
    ).toBeInTheDocument()
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(handle.calls.installRuntimes ?? []).toHaveLength(0)

    const user = userEvent.setup()
    await user.click(within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' }))
    expect(stores.settings.values.neural_rendering).toBe('on')
    expect('dlssNr' in stores.settings.config.launch).toBe(false)

    await user.click(within(section).getByRole('button', { name: 'Download (188 MB)' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    expect(handle.calls.installRuntimes![0]![1]).toBe('dlss-nr')
    await user.click(within(section).getByRole('button', { name: "NVIDIA's release" }))
    await waitFor(() => expect(handle.calls.openLink).toEqual([['dlssnr-source']]))
  })

  test('once installed: verified, with a button that removes it', async () => {
    await openNr('NVIDIA GeForce RTX 5070 Ti Laptop GPU', 'Verified')
    const section = await screen.findByTestId('dlss-nr-section')
    await waitFor(() =>
      expect(within(section).getByText("NVIDIA's DLSS 5 DLL is installed and verified.")).toBeInTheDocument(),
    )
    expect(within(section).queryByRole('button', { name: 'Download (188 MB)' })).not.toBeInTheDocument()
    const user = userEvent.setup()
    await user.click(within(section).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(handle.calls.removeRuntime).toEqual([[expect.any(String), 'dlss-nr']]))
    await waitFor(() => expect(within(section).getByRole('button', { name: 'Download (188 MB)' })).toBeInTheDocument())
  })

  test('a warning, nothing blocked, while frame generation is on too', async () => {
    await openNr('NVIDIA GeForce RTX 5080', 'Verified', { frame_generation: '2x' })
    const section = await screen.findByTestId('dlss-nr-section')
    expect(within(section).queryByTestId('dlss-nr-fg-warning')).not.toBeInTheDocument()
    const user = userEvent.setup()
    await user.click(within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' }))
    expect(within(section).getByTestId('dlss-nr-fg-warning')).toHaveTextContent(
      'DLSS 5 has not been tested with frame generation yet',
    )
    expect(stores.settings.values.neural_rendering).toBe('on')
  })

  test('the switch writes neural_rendering into settings.ini, on then off', async () => {
    await openNr('NVIDIA GeForce RTX 5070', 'Verified')
    const section = await screen.findByTestId('dlss-nr-section')
    const user = userEvent.setup()
    const toggle = within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })
    await user.click(toggle)
    await waitFor(() => expect(handle.calls.saveSettings?.at(-1)?.[1]).toEqual({ neural_rendering: 'on' }))
    expect(toggle).toBeChecked()
    await user.click(toggle)
    await waitFor(() => expect(handle.calls.saveSettings?.at(-1)?.[1]).toEqual({ neural_rendering: 'off' }))
    expect(toggle).not.toBeChecked()
    expect(handle.calls.saveConfig?.some(([config]) => 'dlssNr' in (config as Config).launch) ?? false).toBe(false)
  })

  test('the switch follows settings.ini as F1 left it: at each read, and when a game ends', async () => {
    let file: Record<string, string> = { neural_rendering: 'on' }
    await open({
      tab: /^Image/,
      gpu: 'NVIDIA GeForce RTX 5080',
      commands: {
        loadSettings: async () => ({ ...file }),
        runtimeStatus: async () => [nr('Verified')],
      },
    })
    const section = await screen.findByTestId('dlss-nr-section')
    const toggle = () => within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })
    await waitFor(() => expect(toggle()).toBeChecked())

    // Turned off in F1: the next read of settings.ini shows it.
    file = { neural_rendering: 'off' }
    await stores.settings.loadValues()
    await waitFor(() => expect(toggle()).not.toBeChecked())

    // Turned on in F1 during a game: read again when the game ends.
    file = { neural_rendering: 'on' }
    handle.emit.status(processStatus({ message: 'Starting Play' }))
    handle.emit.status(processStatus({ active: false, message: 'Exited', playedSecs: 60 }))
    await waitFor(() => expect(toggle()).toBeChecked())

    // A line taken out of the file (the game's default) reads as off.
    file = {}
    await stores.settings.loadValues()
    await waitFor(() => expect(toggle()).not.toBeChecked())
  })

  test('neither its switch nor its strengths are listed among the other settings of Advanced', () => {
    const keys = [
      'neural_rendering',
      'neural_intensity',
      'neural_tone',
      'neural_structure',
      'neural_skin',
      'neural_style',
      'neural_level',
    ]
    const placed = unplacedDefinitions([...definitions, ...keys.map((key) => def(key, ['off', 'on']))]).map(
      (d) => d.key,
    )
    for (const key of keys) expect(placed).not.toContain(key)
    expect(placed).toContain('first_person')
  })
})

describe('Frame Warp (Reflex 2)', () => {
  const warp = (status: 'Missing' | 'Installed' | 'Verified') => ({
    id: 'dlss-latewarp',
    title: 'NVIDIA Reflex 2 Frame Warp 310.7',
    detail: '',
    folder: 'dlss',
    status,
    missing: status === 'Missing' ? ['nvngx_latewarp.dll'] : [],
    mismatched: status === 'Installed' ? ['nvngx_latewarp.dll'] : [],
    onRequest: true,
    license: null,
  })
  const openWarp = (gpu: string, status: 'Missing' | 'Installed' | 'Verified' = 'Missing') =>
    open({
      tab: /^Image/,
      gpu,
      commands: {
        runtimeStatus: async () => [warp(status)],
        installRuntimes: async () => [warp('Verified')],
        removeRuntime: async () => [warp('Missing')],
      },
    })

  test.each(['NVIDIA GeForce GTX 1080 Ti', 'AMD Radeon RX 7900 XTX'])('hidden off RTX cards (%s)', async (gpu) => {
    await openWarp(gpu)
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(screen.queryByTestId('frame-warp-section')).not.toBeInTheDocument()
  })

  test.each(['NVIDIA GeForce RTX 2060', 'NVIDIA GeForce RTX 4070 Laptop GPU', 'NVIDIA GeForce RTX 5090'])(
    'on an RTX card (%s): its DLL downloaded on a click only, then removed',
    async (gpu) => {
      await openWarp(gpu)
      const section = await screen.findByTestId('frame-warp-section')
      expect(within(section).getByText(/Experimental, off by default/)).toBeInTheDocument()
      expect(
        within(section).getByText(/1 MB, signed by NVIDIA\) comes from a third-party repository/),
      ).toBeInTheDocument()
      expect(handle.calls.installRuntimes ?? []).toHaveLength(0)
      const user = userEvent.setup()
      expect(within(section).queryByRole('button', { name: 'Remove' })).not.toBeInTheDocument()
      await user.click(within(section).getByRole('button', { name: 'Download (1 MB)' }))
      await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
      expect(handle.calls.installRuntimes![0]![1]).toBe('dlss-latewarp')
      await waitFor(() =>
        expect(within(section).getByText("Frame Warp's DLL is installed and verified.")).toBeInTheDocument(),
      )
      expect(within(section).queryByRole('button', { name: 'Download (1 MB)' })).not.toBeInTheDocument()
      await user.click(within(section).getByRole('button', { name: 'Remove' }))
      await waitFor(() => expect(handle.calls.removeRuntime).toEqual([[expect.any(String), 'dlss-latewarp']]))
    },
  )

  test('another file on disk: both buttons', async () => {
    await openWarp('NVIDIA GeForce RTX 3080', 'Installed')
    const section = await screen.findByTestId('frame-warp-section')
    expect(within(section).getByRole('button', { name: 'Remove' })).toBeInTheDocument()
    expect(within(section).getByRole('button', { name: 'Download (1 MB)' })).toBeInTheDocument()
  })
})

describe('Shortcuts', () => {
  test('Create shortcuts, on Launcher, calls the command and says it was done', async () => {
    await open({ tab: /^Launcher/ })
    await userEvent.setup().click(within(rowOf('Shortcuts')).getByRole('button', { name: 'Create shortcuts' }))
    await waitFor(() => expect(handle.calls.createShortcuts).toHaveLength(1))
    expect(await screen.findByText('Shortcuts created on the Desktop and in the Start menu')).toBeInTheDocument()
  })
})

describe('Textures for the card', () => {
  const GB = 1024 ** 3
  const NAME = 'Textures for the card'
  const openWith = (bytes: number) =>
    open({
      scenario: 'native-ready',
      tab: /^Game/,
      commands: {
        cardTextures: async () => ({ there: true, folder: 'D:\\kept\\gdeflate', bytes, drive: 'D:', free: 100 * GB }),
      },
    })
  const row = () => within(rowOf(NAME))

  test('the row is not there without the native engine', async () => {
    await open({ tab: /^Game/ })
    expect(screen.queryByText(NAME, { selector: 'b' })).not.toBeInTheDocument()
  })

  test('is No at first; a choice is kept, and says what there is and where', async () => {
    await openWith(3 * GB)
    expect(row().getByRole('radio', { name: 'No' })).toBeChecked()
    expect(handle.calls.installRuntimes).toBeUndefined()
    await userEvent.setup().click(row().getByRole('radio', { name: '16 GB' }))
    expect(stores.settings.config.launch.cardTextures).toBe('16')
    await waitFor(() => expect(rowOf(NAME)).toHaveTextContent('3 GB kept on D:, 100 GB free there.'))
  })

  test('another folder is asked for, and the usual one comes back', async () => {
    await openWith(0)
    const user = userEvent.setup()
    await user.click(row().getByRole('radio', { name: '8 GB' }))
    await user.click(row().getByRole('button', { name: 'Other folder…' }))
    await waitFor(() => expect(stores.settings.config.launch.cardTexturesDir).toBe('C:\\Example\\Picked'))
    await user.click(row().getByRole('button', { name: 'Usual folder' }))
    await waitFor(() => expect(stores.settings.config.launch.cardTexturesDir).toBe(''))
  })

  test('emptying asks once, with the size', async () => {
    await openWith(16 * GB)
    const user = userEvent.setup()
    await user.click(row().getByRole('button', { name: 'Empty (16 GB)' }))
    expect(handle.calls.clearCardTextures).toBeUndefined()
    await user.click(row().getByRole('button', { name: 'Click again to delete 16 GB' }))
    await waitFor(() => expect(handle.calls.clearCardTextures).toHaveLength(1))
  })
})

describe('Textures unpacked ahead', () => {
  const GB = 1024 ** 3
  const NAME = 'Unpack textures ahead'
  /** What a backend says there is; its commands do nothing by themselves. */
  const there = (more: Partial<TexturesAhead> = {}): TexturesAhead => ({
    there: true,
    made: 0,
    drive: 'D:',
    free: 100 * GB,
    running: false,
    done: 0,
    of: 0,
    left: 0,
    ready: null,
    why: null,
    ...more,
  })
  const openWith = (more: Partial<TexturesAhead> = {}) =>
    open({ scenario: 'native-ready', tab: /^Game/, commands: { texturesAhead: async () => there(more) } })
  const row = () => within(rowOf(NAME))
  const pick = (name: string) => userEvent.setup().click(row().getByRole('radio', { name }))

  test('the row is not there without the native engine', async () => {
    await open({ tab: /^Game/ })
    expect(screen.queryByText(NAME, { selector: 'b' })).not.toBeInTheDocument()
  })

  test('is No at first, and a choice says its room and begins nothing by itself', async () => {
    await openWith()
    expect(row().getByRole('radio', { name: 'No' })).toBeChecked()
    expect(row().queryByRole('button', { name: 'Start' })).not.toBeInTheDocument()
    await pick('Large ones')
    expect(rowOf(NAME)).toHaveTextContent('Takes about 17 GB. 100 GB are free on D:.')
    expect(stores.settings.config.launch.texturesAhead).toBe('large')
    expect(handle.calls.startTextures).toBeUndefined()
    await userEvent.setup().click(row().getByRole('button', { name: 'Start' }))
    await waitFor(() => expect(handle.calls.startTextures).toHaveLength(1))
    expect(handle.calls.startTextures![0]![1]).toBe(false)
  })

  test('without the room, the 20 GB that stay free included, it cannot begin and says why', async () => {
    await openWith()
    await pick('All')
    expect(rowOf(NAME)).toHaveTextContent('Not enough room: 172 GB are needed on D:, with 20 GB left free, and 100 GB')
    expect(row().getByRole('button', { name: 'Start' })).toBeDisabled()
    await pick('Large ones')
    expect(row().getByRole('button', { name: 'Start' })).toBeEnabled()
  })

  test('nor where the game is told to use none of them', async () => {
    await openWith()
    await pick('Large ones')
    stores.settings.setLaunch('dstorageCacheGb', 0)
    await waitFor(() => expect(rowOf(NAME)).toHaveTextContent('the game would not use them'))
    expect(row().getByRole('button', { name: 'Start' })).toBeDisabled()
  })

  test('says how far it is, is paused, and goes on', async () => {
    await open({ scenario: 'native-ready', tab: /^Game/ })
    await pick('Large ones')
    const user = userEvent.setup()
    await user.click(row().getByRole('button', { name: 'Start' }))
    expect(await row().findByText('34% done, about 10 min left')).toBeInTheDocument()
    expect(row().getByRole('progressbar')).toHaveAttribute('aria-valuenow', '34')
    await user.click(row().getByRole('button', { name: 'Pause' }))
    expect(await row().findByRole('button', { name: 'Go on' })).toBeEnabled()
    expect(row().getByRole('button', { name: 'Delete (5.4 GB)' })).toBeInTheDocument()
  })

  test('another choice pauses the one that is being made', async () => {
    await openWith({ running: true, done: 1, of: 9, left: 60 })
    await pick('Large ones')
    await waitFor(() => expect(handle.calls.pauseTextures).toHaveLength(1))
  })

  test('a game that paused it is named, and all of them hold the large ones', async () => {
    await openWith({ why: 'game', done: 1, of: 9 })
    await pick('Large ones')
    expect(rowOf(NAME)).toHaveTextContent('Paused for the game')
    cleanup()
    await openWith({ ready: 'all', made: 142 * GB, free: 1 * GB })
    await pick('Large ones')
    expect(rowOf(NAME)).toHaveTextContent('These textures are ready.')
    expect(row().queryByRole('button', { name: 'Start' })).not.toBeInTheDocument()
  })

  test('deleting asks once, with the size', async () => {
    await openWith({ made: 16 * GB })
    const user = userEvent.setup()
    await user.click(row().getByRole('button', { name: 'Delete (16 GB)' }))
    expect(handle.calls.deleteTextures).toBeUndefined()
    await user.click(row().getByRole('button', { name: 'Click again to delete 16 GB' }))
    await waitFor(() => expect(handle.calls.deleteTextures).toHaveLength(1))
  })

  test('a refusal is an error notice', async () => {
    const startTextures = async () => {
      throw new Error('Close the game first')
    }
    await open({
      scenario: 'native-ready',
      tab: /^Game/,
      commands: { texturesAhead: async () => there(), startTextures },
    })
    await pick('Large ones')
    await userEvent.setup().click(row().getByRole('button', { name: 'Start' }))
    await waitFor(() => expect(stores.notices.items.map((n) => n.body)).toEqual(['Close the game first']))
  })
})

describe('Driver and cache', () => {
  test('a kept texture limit outside the presets is selected until another option is chosen', async () => {
    await open({
      tab: /^Game/,
      bootstrap: (boot) => ({
        ...boot,
        definitions,
        config: { ...boot.config, launch: { ...boot.config.launch, dstorageCacheGb: 100 } },
      }),
    })
    const cache = within(rowOf('Textures kept ready'))
    expect(cache.getAllByRole('radio')).toHaveLength(7)
    const kept = cache.getByRole('radio', { name: '100 GB' })
    expect(kept).toBeChecked()
    expect(stores.settings.config.launch.dstorageCacheGb).toBe(100)
    expect(handle.calls.saveConfig).toBeUndefined()

    await userEvent.setup().click(kept)
    expect(handle.calls.saveConfig).toBeUndefined()

    const preset = cache.getByRole('radio', { name: '40 GB' })
    await userEvent.setup().click(preset)
    expect(preset).toBeChecked()
    expect(cache.getAllByRole('radio')).toHaveLength(6)
    expect(cache.queryByRole('radio', { name: '100 GB' })).not.toBeInTheDocument()
    expect(stores.settings.config.launch.dstorageCacheGb).toBe(40)
    expect(handle.calls.saveConfig).toHaveLength(1)
  })

  test('the Auto texture limit has just the six presets', async () => {
    await open({ tab: /^Game/ })
    const cache = within(rowOf('Textures kept ready'))
    expect(cache.getAllByRole('radio').map((radio) => radio.textContent?.trim())).toEqual([
      'Auto',
      'Off',
      '20 GB',
      '40 GB',
      '65 GB',
      '200 GB',
    ])
    expect(cache.getByRole('radio', { name: 'Auto' })).toBeChecked()
  })

  test('Clear shader cache: the first click arms it, and it disarms after 5 s', async () => {
    await open({ tab: /^Game/ })
    const button = () => within(rowOf('Clear shader cache')).getByRole('button')
    expect(button()).toHaveTextContent('Clear')
    vi.useFakeTimers()
    fireEvent.click(button())
    expect(button()).toHaveTextContent('Click again to clear')
    expect(handle.calls.clearShaderCache).toBeUndefined()
    vi.advanceTimersByTime(4900)
    expect(button()).toHaveTextContent('Click again to clear')
    vi.advanceTimersByTime(200)
    await vi.waitFor(() => expect(button()).toHaveTextContent(/^Clear$/))
    expect(handle.calls.clearShaderCache).toBeUndefined()
  })

  test('a second click within 5 s clears the cache, then asks for the pipelines status again', async () => {
    await open({ tab: /^Game/ })
    const refresh = vi.spyOn(stores.prepare, 'refresh')
    const button = () => within(rowOf('Clear shader cache')).getByRole('button')
    fireEvent.click(button())
    fireEvent.click(button())
    await waitFor(() => expect(handle.calls.clearShaderCache).toHaveLength(1))
    expect(handle.calls.clearShaderCache![0]![0]).toEqual(stores.settings.config)
    await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1))
    await waitFor(() => expect(button()).toHaveTextContent('Cleared'))
    expect(button()).toBeDisabled()
  })

  test('a refused clear shows an error notice and disarms', async () => {
    await open({
      tab: /^Game/,
      commands: {
        clearShaderCache: async () => {
          throw new Error('In use')
        },
      },
    })
    const button = () => within(rowOf('Clear shader cache')).getByRole('button')
    fireEvent.click(button())
    fireEvent.click(button())
    await waitFor(() => expect(stores.notices.items.map((n) => n.tone)).toEqual(['error']))
    expect(stores.notices.items[0]!.body).toContain('In use')
    await waitFor(() => expect(button()).toHaveTextContent(/^Clear$/))
  })

  test('the NVIDIA driver profile button starts a profile run with the configuration', async () => {
    await open({ tab: /^Game/ })
    await userEvent
      .setup()
      .click(within(rowOf('NVIDIA driver profile')).getByRole('button', { name: 'Apply NVIDIA driver profile' }))
    expect(handle.calls.startProcess).toHaveLength(1)
    expect(handle.calls.startProcess![0]![1]).toBe('profile')
    expect(handle.calls.startProcess![0]![2]).toBe(false)
    expect(handle.calls.startProcess![0]![0]).toEqual(stores.settings.config)
  })

  test('a refused profile run is an error notice', async () => {
    await open({
      tab: /^Game/,
      commands: {
        startProcess: async () => {
          throw new Error('Another process is running')
        },
      },
    })
    await userEvent
      .setup()
      .click(within(rowOf('NVIDIA driver profile')).getByRole('button', { name: 'Apply NVIDIA driver profile' }))
    await waitFor(() => expect(stores.notices.items).toHaveLength(1))
    expect(stores.notices.items[0]).toMatchObject({ tone: 'error' })
    expect(stores.notices.items[0]!.body).toContain('Another process is running')
  })
})

describe('Advanced', () => {
  test('lists every definition no row places, and the raw options with their wrong parts', async () => {
    await open({ tab: /^Advanced/ })
    const unplaced = unplacedDefinitions(definitions).filter((d) => !d.advanced)
    expect(unplaced.map((d) => d.key)).toEqual(['first_person', 'hud_scale', 'exposure'])
    for (const label of ['First-person view', 'HUD scale', 'Brightness']) {
      expect(screen.getByText(label, { selector: 'b' })).toBeInTheDocument()
    }
    const raw = screen.getByRole('textbox', { name: 'Options passed to the game' })
    await userEvent.setup().type(raw, 'LEONIDA_A=1; bad{Tab}')
    expect(await screen.findByText('Not passed to the game: bad')).toBeInTheDocument()
    expect(stores.settings.config.launch.advanced).toBe('LEONIDA_A=1; bad')
  })

  test('a setting the locale files do not know yet shows the backend’s English name and description, not ids', async () => {
    const brandNew = def('brand_new_key', ['off', 'on'], false, {
      label: 'Brand new setting',
      description: 'What a newer game reads from this setting.',
    })
    await open({ tab: /^Advanced/, bootstrap: (boot) => ({ ...boot, definitions: [...definitions, brandNew] }) })
    const row = rowOf('Brand new setting')
    expect(row).toHaveTextContent('What a newer game reads from this setting.')
    expect(row).not.toHaveTextContent('setting.brand_new_key')
  })

  test('a number row keeps a number, an empty field is null, a bad one is refused with a notice', async () => {
    await open({ tab: /^Advanced/ })
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    const user = userEvent.setup()
    const budget = within(rowOf('Stream budget')).getByRole('textbox')
    await user.type(budget, '512{Tab}')
    expect(setLaunch).toHaveBeenLastCalledWith('streamBudget', 512)
    expect(within(rowOf('Stream budget')).getByText('MB')).toBeInTheDocument()
    await user.clear(budget)
    await user.tab()
    expect(setLaunch).toHaveBeenLastCalledWith('streamBudget', null)
    await user.type(budget, 'abc{Tab}')
    expect(stores.notices.items.map((n) => n.title)).toEqual(['Enter a valid number for Stream budget.'])
    expect(setLaunch).toHaveBeenCalledTimes(2)
  })

  test('the texture sharpness and the 16x filtering are on Image: the game’s defaults, written to its settings', async () => {
    await open()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const radios = within(rowOf('Texture sharpness')).getAllByRole('radio')
    expect(radios.map((r) => r.textContent?.trim())).toEqual(['Off', 'Soft', 'Full'])
    expect(radios[1]).toBeChecked()
    await userEvent.setup().click(radios[2]!)
    expect(setValue).toHaveBeenLastCalledWith('texture_sharpness', 'full')
    const filtering = within(rowOf('Roads and walls sharp far away (16x)')).getByRole('switch')
    expect(filtering).toBeChecked()
    await userEvent.setup().click(filtering)
    expect(setValue).toHaveBeenLastCalledWith('anisotropic_16', 'off')
  })

  test('the untested fold is closed, counts the definitions, groups them, and its rows write through setValue', async () => {
    await open({ tab: /^Advanced/ })
    const fold = screen.getByRole('button', { name: /Untested engine settings/ })
    expect(fold).toHaveAttribute('aria-expanded', 'false')
    expect(fold).toHaveTextContent('6 values the game reads directly. Their effect has not been checked yet.')
    expect(screen.queryByText('Water quality', { selector: 'b' })).not.toBeInTheDocument()
    const user = userEvent.setup()
    await user.click(fold)
    expect(screen.getByRole('heading', { name: 'Water and reflections' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Shadows and ray tracing' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Other' })).toBeInTheDocument()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const water = within(rowOf('Water quality')).getByRole('slider')
    expect(water).toHaveAttribute('aria-valuetext', 'Auto')
    water.focus()
    await user.keyboard('{End}{ArrowLeft}')
    expect(setValue).toHaveBeenLastCalledWith('water_quality', 'high')
    await user.click(within(rowOf('Ray-traced moving shadows')).getByRole('radio', { name: 'On' }))
    expect(setValue).toHaveBeenLastCalledWith('rt_dynamic_shadows', 'on')
  })

  test('the same fold in French has the French names and Oui / Non', async () => {
    await open({ tab: /^Advanced/ })
    stores.settings.setLanguage('fr')
    const fold = await screen.findByRole('button', { name: /Réglages moteur non testés/ })
    await userEvent.setup().click(fold)
    expect(screen.getByText('Qualité de l’eau', { selector: 'b' })).toBeInTheDocument()
    expect(within(rowOf('Ombres mobiles en ray tracing')).getByRole('radio', { name: 'Oui' })).toBeInTheDocument()
  })
})

describe('search', () => {
  test('finds rows across every tab, groups them by tab, and leaves when emptied', async () => {
    await open()
    const user = userEvent.setup()
    await user.type(screen.getByRole('searchbox', { name: 'Search settings' }), 'frame')
    expect(screen.getByRole('heading', { name: 'Image' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Display' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Advanced' })).toBeInTheDocument()
    expect(screen.getByText('Frame-rate cap', { selector: 'b' })).toBeInTheDocument()
    expect(screen.getByText('Frame generation', { selector: 'b' })).toBeInTheDocument()
    expect(screen.queryByText('Texture detail', { selector: 'b' })).not.toBeInTheDocument()
    // No tab is the current one meanwhile; a press on one ends the search there.
    expect(nav().querySelector('[aria-current]')).toBeNull()
    await user.clear(screen.getByRole('searchbox', { name: 'Search settings' }))
    expect(screen.getByText('Texture detail', { selector: 'b' })).toBeInTheDocument()
    await user.type(screen.getByRole('searchbox', { name: 'Search settings' }), 'frame')
    await goTab(/^Launcher/)
    expect(screen.getByRole('searchbox', { name: 'Search settings' })).toHaveValue('')
    expect(screen.getByText('Theme', { selector: 'b' })).toBeInTheDocument()
  })

  describe('the controls, which are in the game', () => {
    const WHERE = 'Controls, keys and button icons are in the game: press F1, then Controls or Keys'
    const panel = () => within(screen.getByTestId('settings-panel'))

    test('are said beside the tabs, whichever is open', async () => {
      await open()
      expect(screen.getByTestId('controls-hint')).toHaveTextContent(WHERE)
      await goTab(/^Launcher/)
      expect(screen.getByTestId('controls-hint')).toHaveTextContent(WHERE)
      expect(panel().queryByText(WHERE)).not.toBeInTheDocument()
    })

    test.each(['controls', 'keyboard', 'mouse', 'PlayStation', 'icons', 'sensitivity', 'bindings'])(
      'are the answer to a search for "%s"',
      async (word) => {
        await open()
        await userEvent.setup().type(screen.getByRole('searchbox', { name: 'Search settings' }), word)
        expect(panel().getByRole('heading', { name: 'Controls' })).toBeInTheDocument()
        expect(panel().getByText(WHERE)).toBeInTheDocument()
        expect(screen.queryByText(/No setting matches/)).not.toBeInTheDocument()
      },
    )

    test('are found in the language of the window and in English, and not by any other search', async () => {
      await open()
      const user = userEvent.setup()
      stores.settings.setLanguage('fr')
      const box = await screen.findByRole('searchbox', { name: 'Rechercher un réglage' })
      for (const [word, found] of [
        ['manette', true],
        ['icones', true],
        ['keyboard', true],
        ['netteté', false],
      ] as const) {
        await user.clear(box)
        await user.type(box, word)
        expect(panel().queryByText(/appuie sur F1, puis Commandes ou Touches/) !== null, word).toBe(found)
      }
    })
  })

  test('finds DLSS 5, which is no row of the layout', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 5080' })
    await userEvent.setup().type(screen.getByRole('searchbox', { name: 'Search settings' }), 'neural')
    expect(screen.getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' })).toBeInTheDocument()
    expect(screen.queryByText(/No setting matches/)).not.toBeInTheDocument()
  })

  test('finds a setting the locale files do not know by the English name and description the row shows, never by its id', async () => {
    const brandNew = def('brand_new_key', ['off', 'on'], false, {
      label: 'Brand new thing',
      description: 'What a newer game reads.',
    })
    await open({ bootstrap: (boot) => ({ ...boot, definitions: [...definitions, brandNew] }) })
    const user = userEvent.setup()
    const box = screen.getByRole('searchbox', { name: 'Search settings' })
    await user.type(box, 'brand')
    expect(screen.getByText('Brand new thing', { selector: 'b' })).toBeInTheDocument()
    await user.clear(box)
    await user.type(box, 'newer game')
    expect(screen.getByText('Brand new thing', { selector: 'b' })).toBeInTheDocument()
    // The id is not what the row shows: "setting.brand_new_key.label" finds nothing, and so does its word "setting".
    await user.clear(box)
    await user.type(box, 'setting')
    expect(screen.queryByText('Brand new thing', { selector: 'b' })).not.toBeInTheDocument()
    await user.clear(box)
    await user.type(box, 'brand_new_key')
    expect(screen.queryByText('Brand new thing', { selector: 'b' })).not.toBeInTheDocument()
  })

  test('ignores accents and case, reaches the untested settings, and says so when nothing matches', async () => {
    await open()
    const user = userEvent.setup()
    stores.settings.setLanguage('fr')
    const box = await screen.findByRole('searchbox', { name: 'Rechercher un réglage' })
    await user.type(box, 'ÉCLAIRAGE')
    expect(await screen.findByText(/Aucun réglage ne correspond/)).toBeInTheDocument()
    await user.clear(box)
    await user.type(box, 'qualite de l eau')
    expect(screen.getByText(/Aucun réglage ne correspond/)).toBeInTheDocument()
    await user.clear(box)
    await user.type(box, 'QUALITE DE L’EAU')
    expect(screen.getByText('Qualité de l’eau', { selector: 'b' })).toBeInTheDocument()
  })

  test('a row found by search is live', async () => {
    await open()
    const user = userEvent.setup()
    await user.type(screen.getByRole('searchbox', { name: 'Search settings' }), 'sharpness')
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await user.click(within(rowOf('Texture sharpness')).getByRole('radio', { name: 'Off' }))
    expect(setValue).toHaveBeenCalledWith('texture_sharpness', 'off')
  })
})

describe("the F1 menu file under the launcher's defaults", () => {
  const values = {
    'menu_style.display_mode': 'windowed',
    'menu_style.stream_budget': '4000',
    'menu_style.mfg_unlocker': '1',
  }

  test('the display mode at its default says what F1 keeps, and a choice made here wins as before', async () => {
    await open({ tab: /^Display/, values })
    const row = rowOf('Display mode')
    const kept = within(row).getByRole('radio', { name: 'Game default (F1: Windowed)' })
    expect(kept).toBeChecked()
    expect(row).not.toHaveAttribute('data-changed')
    await userEvent.setup().click(within(row).getByRole('radio', { name: 'Borderless' }))
    await stores.settings.flush()
    expect(within(rowOf('Display mode')).getByRole('radio', { name: 'Game default' })).not.toBeChecked()
  })

  test('a budget left empty shows the F1 budget, and the MFG Unlocker the F1 switch', async () => {
    await open({ tab: /^Advanced/, values })
    const field = within(rowOf('Stream budget')).getByRole('textbox')
    expect(field).toHaveValue('')
    expect(field).toHaveAttribute('placeholder', '4000 (F1)')
    expect(within(rowOf('Video memory budget')).getByRole('textbox')).toHaveAttribute('placeholder', 'Auto')
    await goTab(/^Image/)
    expect(within(rowOf('MFG Unlocker')).getByRole('switch')).toBeChecked()
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
  })
})
