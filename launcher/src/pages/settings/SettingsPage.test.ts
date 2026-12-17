import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { flushSync } from 'svelte'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import App from '../../app/App.svelte'
import type { Backend } from '../../lib/backend'
import type { Config, Definition } from '../../lib/backend/types'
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
  def('frame_rate', ['30', '40', '60']),
  def('texture_detail', ['full', '1 level down', '2 levels down']),
  def(
    'gamma',
    Array.from({ length: 31 }, (_, i) => String(i)),
    false,
    { description: 'The picture’s gamma, 2.4 at the title’s default of 15 (gamma x 0.0533 + 1.6).' },
  ),
  def('motion_blur', ['off', 'on']),
  def('motion_blur_limit', ['4', '8', '12', '16', '24', '32']),
  def('motion_blur_scale', ['0.25', '0.5', '0.75', '1', '1.5', '2']),
  def('upscaler', ['off', 'dlss', 'fsr', 'dittosr']),
  def('upscaler_mode', ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance']),
  def('upscaler_sharpening', ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1'], false, {
    defaultDetail: 'off',
  }),
  def('frame_generation', ['off', '2x', '3x', '4x']),
  def('frame_generator', ['dlss', 'fsr', 'mvfg', 'ditto']),
  def('reflex', ['off', 'on', 'boost']),
  def('taa', ['0', '1', '2']),
  def('sync_interval', ['1', '2', '3', '4']),
  def('scaling_mode', ['1/1', '2/3']),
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
  localStorage.setItem('mandy.setupSeen', '1')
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

  test('are four, each with the number of its values changed from default; no Keybinds (keys are set in the game)', async () => {
    await open({ values: { upscaler: 'dlss', frame_generation: '2x', frame_rate: '60', first_person: 'on' } })
    const names = within(nav())
      .getAllByRole('button')
      .map((b) => b.textContent?.replace(/\d+$/, '').trim())
    expect(names).toEqual(['Graphics', 'Upscaling & FG', 'Game & Paths', 'Advanced'])
    // The short label fits one line beside the count; the whole title is the tooltip.
    expect(within(nav()).getByRole('button', { name: /^Upscaling/ })).toHaveAttribute('title', 'Upscaling & Frame Gen')
    const count = (name: RegExp) =>
      within(within(nav()).getByRole('button', { name })).queryByText(/^\d+$/)?.textContent ?? null
    expect(count(/^Graphics/)).toBe('1')
    expect(count(/^Upscaling/)).toBe('2')
    expect(count(/^Game/)).toBeNull()
    expect(count(/^Advanced/)).toBe('1')
    expect(within(nav()).getByRole('button', { name: /^Graphics/ })).toHaveAttribute('aria-current', 'page')
  })

  test('the summary counts every change, or says only that it applies at the next start', async () => {
    await open({ values: { upscaler: 'dlss', frame_generation: '2x', frame_rate: '60' } })
    expect(screen.getByText('3 changed from default · applies at next start')).toBeInTheDocument()
    stores.settings.setValue('frame_rate', 'default')
    stores.settings.setValue('upscaler', 'default')
    stores.settings.setValue('frame_generation', 'default')
    expect(await screen.findByText('Applies at next start')).toBeInTheDocument()
    stores.settings.setValue('frame_rate', '30')
    expect(await screen.findByText('1 changed from default · applies at next start')).toBeInTheDocument()
  })

  test('a tab shows its own sections; the others are gone', async () => {
    await open()
    expect(screen.getByRole('heading', { name: 'Display' })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: 'Language' })).not.toBeInTheDocument()
    await goTab(/^Game/)
    expect(screen.getByRole('heading', { name: 'Language' })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: 'Display' })).not.toBeInTheDocument()
    expect(within(nav()).getByRole('button', { name: /^Game/ })).toHaveAttribute('aria-current', 'page')
  })
})

describe('a change goes to the store of its source', () => {
  test('launch: a switch and a segmented control', async () => {
    await open()
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(within(rowOf('Ultrawide')).getByRole('switch'))
    expect(setLaunch).toHaveBeenLastCalledWith('ultrawide', true)
    await userEvent.setup().click(within(rowOf('Graphics preset')).getByRole('radio', { name: 'Series S' }))
    expect(setLaunch).toHaveBeenLastCalledWith('console', 'series-s')
  })

  test('the graphics preset: PS5 Pro says what it is, keeps the other settings, and a console takes it off', async () => {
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
    expect(rowOf('Graphics preset')).toHaveTextContent('not measured on a PS5 Pro')
    expect(rowOf('Graphics preset')).not.toHaveTextContent('less than 12 GB')
    expect(stores.settings.config.launch.console).toBe('series-x')
    expect(stores.settings.values).toEqual({ mirror_quality: 'low', picture_preset: 'ps5-pro' })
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
    const box = within(rowOf('Global illumination quality')).getByRole('combobox')
    // Saved above the limit by an earlier version: it shows as what the game runs.
    expect(box).toHaveTextContent('High')
    await user.click(box)
    const options = screen.getAllByRole('option')
    expect(options.map((o) => o.textContent?.trim())).toEqual(['Auto', 'Low', 'Medium', 'High'])
    expect(options.some((o) => o.hasAttribute('aria-disabled'))).toBe(false)
  })

  test('launch: a select (resolution, through the top-layer list) and the worker count as a number', async () => {
    await open()
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    const user = userEvent.setup()
    await user.click(within(rowOf('Resolution')).getByRole('combobox'))
    await user.click(screen.getByRole('option', { name: '2560 × 1440' }))
    expect(setLaunch).toHaveBeenLastCalledWith('resolution', '2560x1440')
    await goTab(/^Advanced/)
    await user.click(within(rowOf('Subrender workers')).getByRole('combobox'))
    await user.click(screen.getByRole('option', { name: '12' }))
    expect(setLaunch).toHaveBeenLastCalledWith('subrenderWorkers', 12)
  })

  test('setting: a segmented control writes the definition value, Auto writes default', async () => {
    await open({ values: { frame_rate: '60' } })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const user = userEvent.setup()
    const group = within(rowOf('Frame-rate cap'))
    expect(group.getByRole('radio', { name: '60' })).toBeChecked()
    await user.click(group.getByRole('radio', { name: '30' }))
    expect(setValue).toHaveBeenLastCalledWith('frame_rate', '30')
    await user.click(group.getByRole('radio', { name: 'Auto' }))
    expect(setValue).toHaveBeenLastCalledWith('frame_rate', 'default')
  })

  test('setting: a slider writes on release, the step it snapped to, and its readout follows the setting', async () => {
    await open({ values: { motion_blur_scale: '1.5' } })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const strength = within(rowOf('Motion blur strength'))
    expect(strength.getByRole('slider')).toHaveValue('1.5')
    expect(strength.getByText('1.50×')).toBeInTheDocument()
    fireEvent.input(strength.getByRole('slider'), { target: { value: '1.25' } })
    expect(setValue).not.toHaveBeenCalled()
    fireEvent.change(strength.getByRole('slider'), { target: { value: '1.25' } })
    expect(setValue.mock.calls).toEqual([['motion_blur_scale', '1']])
    fireEvent.change(strength.getByRole('slider'), { target: { value: '1' } })
    expect(setValue).toHaveBeenLastCalledWith('motion_blur_scale', '1')
  })

  test('sharpening: an absent key reads off and writes nothing; a step to 0.2 writes 0.2 (never default)', async () => {
    await open({ tab: /^Upscaling/ })
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const sharpening = within(rowOf('Sharpening'))
    expect(sharpening.getByRole('slider')).toHaveValue('0')
    expect(sharpening.getByText('Off')).toBeInTheDocument()
    expect(setValue).not.toHaveBeenCalled()
    fireEvent.change(sharpening.getByRole('slider'), { target: { value: '0.2' } })
    expect(setValue.mock.calls).toEqual([['upscaler_sharpening', '0.2']])
    await waitFor(() => expect(sharpening.getByText('0.2')).toBeInTheDocument())
    expect(rowOf('Sharpening')).toHaveAttribute('data-changed', 'true')
    fireEvent.change(sharpening.getByRole('slider'), { target: { value: '0' } })
    expect(setValue).toHaveBeenLastCalledWith('upscaler_sharpening', 'off')
  })

  test('gamma: an absent key sits at the title’s 15 (2.40); 0 can be chosen (1.60); the readouts are the title’s formula', async () => {
    await open()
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
    await open({ tab: /^Game/ })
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
    await open({ tab: /^Game/ })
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
    await open({ tab: /^Game/ })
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
    stores.settings.setLaunch('ultrawide', true)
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
    await open({ values: { frame_rate: '60' } })
    expect(rowOf('Frame-rate cap')).toHaveAttribute('data-changed', 'true')
    expect(rowOf('Gamma')).not.toHaveAttribute('data-changed')
  })
})

describe('Saved and errors', () => {
  test('the Saved mark shows after a change that was written, not before', async () => {
    await open()
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
    await userEvent.setup().click(within(rowOf('Ultrawide')).getByRole('switch'))
    expect(await screen.findByText('Saved')).toBeInTheDocument()
  })

  test('a failed write shows its message and no Saved', async () => {
    await open({
      commands: {
        saveConfig: async () => {
          throw new Error('Disk full')
        },
      },
    })
    await userEvent.setup().click(within(rowOf('Ultrawide')).getByRole('switch'))
    expect(await screen.findByRole('alert')).toHaveTextContent('Not saved: Disk full')
    expect(screen.queryByText('Saved')).not.toBeInTheDocument()
  })
})

describe('Reset tab', () => {
  test('on Graphics resets that tab through the settings store', async () => {
    await open({ values: { frame_rate: '60' } })
    const resetTab = vi.spyOn(stores.settings, 'resetTab')
    await userEvent.setup().click(screen.getByRole('button', { name: 'Reset tab' }))
    expect(resetTab).toHaveBeenCalledWith('graphics')
    await waitFor(() => expect(rowOf('Frame-rate cap')).not.toHaveAttribute('data-changed'))
  })
})

describe('names a screen reader can tell apart', () => {
  test('the theme swatches are a group named after the row', async () => {
    await open({ tab: /^Game/ })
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

  test('an AMD card gets a greyed button and the reason instead of the hint', async () => {
    await open({ tab: /^Game/, gpu: 'AMD Radeon RX 7900 XTX' })
    const profile = rowOf('NVIDIA driver profile')
    await waitFor(() => expect(within(profile).getByRole('button', { name: /^Apply/ })).toBeDisabled())
    expect(profile).toHaveTextContent('Only for NVIDIA graphics cards')
    expect(profile).not.toHaveTextContent('Shader cache size and threading')
  })
})

describe('Display mode and HDR', () => {
  const lastSaved = () => (handle.calls.saveConfig ?? []).at(-1)?.[0] as Config | undefined

  test('sit in Graphics › Display at Game default, unchanged, with their hints', async () => {
    await open()
    for (const label of ['Display mode', 'HDR']) {
      const row = rowOf(label)
      expect(within(row).getByRole('radio', { name: 'Game default' })).toBeChecked()
      expect(row).not.toHaveAttribute('data-changed')
    }
    expect(
      within(rowOf('Display mode')).getByText(
        '“Game default” keeps the choice you make in the game (F1 or Alt+Enter). “Borderless” or “Windowed” here always wins over it. Applies at the next start.',
      ),
    ).toBeInTheDocument()
    expect(within(rowOf('HDR')).getByRole('radio', { name: 'On' })).not.toBeChecked()
  })

  test('a choice is written to the launch options of config.json: Windowed and Off, then Borderless, and HDR back to Game default writes default and is no longer marked', async () => {
    await open()
    const user = userEvent.setup()
    await user.click(within(rowOf('Display mode')).getByRole('radio', { name: 'Windowed' }))
    await user.click(within(rowOf('HDR')).getByRole('radio', { name: 'Off' }))
    await stores.settings.flush()
    expect(lastSaved()?.launch).toMatchObject({ displayMode: 'windowed', hdr: 'off' })
    expect(rowOf('Display mode')).toHaveAttribute('data-changed', 'true')
    expect(rowOf('HDR')).toHaveAttribute('data-changed', 'true')
    await user.click(within(rowOf('Display mode')).getByRole('radio', { name: 'Borderless' }))
    await user.click(within(rowOf('HDR')).getByRole('radio', { name: 'Game default' }))
    await stores.settings.flush()
    expect(lastSaved()?.launch).toMatchObject({ displayMode: 'borderless', hdr: 'default' })
    expect(rowOf('HDR')).not.toHaveAttribute('data-changed')
  })
})

describe('the MFG Unlocker row', () => {
  test('turning it on selects DLSS frame generation (2x when it was off); it is usable with frame generation off', async () => {
    await open({ tab: /^Upscaling/, values: { frame_generation: 'off', frame_generator: 'fsr' } })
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
    await open({ tab: /^Upscaling/, values: { frame_generation: '3x', frame_generator: 'dlss' } })
    stores.settings.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(within(rowOf('MFG Unlocker')).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue.mock.calls).toEqual([['frame_generation', 'off']])
    expect(within(rowOf('Frame generation')).getByRole('radio', { name: 'Off' })).toBeChecked()
  })

  test('turning it off leaves FSR frame generation alone', async () => {
    await open({ tab: /^Upscaling/, values: { frame_generation: '3x', frame_generator: 'fsr' } })
    stores.settings.setLaunch('useMfgUnlocker', true)
    const setValue = vi.spyOn(stores.settings, 'setValue')
    await userEvent.setup().click(within(rowOf('MFG Unlocker')).getByRole('switch'))
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
    expect(setValue).not.toHaveBeenCalled()
  })
})

describe('the frame generation stack', () => {
  test('the Upscaler and Generator rows offer every choice settings.rs defines: DittoSR, MVFG and Auto stay', async () => {
    await open({ tab: /^Upscaling/, values: { frame_generation: '2x' } })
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

describe('the recommended block', () => {
  const block = () => screen.getByTestId('recommended-block')
  const ALL_DLSS = {
    upscaler: 'dlss',
    upscaler_mode: 'quality',
    frame_generation: '2x',
    frame_generator: 'dlss',
    reflex: 'on',
  }

  test('8 GB NVIDIA: the card, then Series S with the DLSS setup; Apply sets it all at once, never the MFG Unlocker', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU', vramGb: 8 })
    expect(within(block()).getByText('Recommended for your PC')).toBeInTheDocument()
    expect(within(block()).getByText('NVIDIA GeForce RTX 4070 Laptop GPU · 8 GB')).toBeInTheDocument()
    expect(within(block()).getByText('Series S · DLSS Quality · FG DLSS 2× · Reflex')).toBeInTheDocument()
    const setValue = vi.spyOn(stores.settings, 'setValue')
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(within(block()).getByRole('button', { name: 'Apply' }))
    expect(setLaunch.mock.calls).toEqual([['console', 'series-s']])
    expect(setValue.mock.calls).toEqual([
      ['upscaler', 'dlss'],
      ['upscaler_mode', 'quality'],
      ['frame_generation', '2x'],
      ['frame_generator', 'dlss'],
      ['reflex', 'on'],
    ])
    expect(await within(block()).findByText('Applied')).toBeInTheDocument()
    expect(within(block()).queryByRole('button', { name: 'Apply' })).not.toBeInTheDocument()
    expect(within(rowOf('Graphics preset')).getByRole('radio', { name: 'Series S' })).toBeChecked()
  })

  test('16 GB NVIDIA: Series X, and nothing to change on the profile', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 4080', vramGb: 16 })
    expect(within(block()).getByText('NVIDIA GeForce RTX 4080 · 16 GB')).toBeInTheDocument()
    expect(within(block()).getByText('Series X · DLSS Quality · FG DLSS 2× · Reflex')).toBeInTheDocument()
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(within(block()).getByRole('button', { name: 'Apply' }))
    expect(setLaunch).not.toHaveBeenCalled()
    expect(stores.settings.values).toMatchObject(ALL_DLSS)
  })

  test('under 7 GB the textures go two levels down, and Apply sets them too', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 3050', vramGb: 6 })
    expect(
      within(block()).getByText('Series S · Textures −2 levels · DLSS Quality · FG DLSS 2× · Reflex'),
    ).toBeInTheDocument()
    await userEvent.setup().click(within(block()).getByRole('button', { name: 'Apply' }))
    expect(stores.settings.values.texture_detail).toBe('2 levels down')
  })

  test('a card that is not NVIDIA gets the FSR setup and no Reflex', async () => {
    await open({ gpu: 'AMD Radeon RX 7900 XTX', vramGb: 24 })
    expect(within(block()).getByText('Series X · FSR Quality · FG FSR 2×')).toBeInTheDocument()
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await userEvent.setup().click(within(block()).getByRole('button', { name: 'Apply' }))
    expect(setLaunch).not.toHaveBeenCalled()
    expect(stores.settings.values.frame_generator).toBe('fsr')
    expect(stores.settings.values.reflex).toBeUndefined()
  })

  test('a card whose name is not known: FSR, no profile, no card line', async () => {
    await open({
      commands: { hardwareInfo: async () => ({ gpu: null, vramBytes: null, logicalCores: 16, os: 'Windows 11' }) },
    })
    expect(within(block()).getByText('FSR Quality · FG FSR 2×')).toBeInTheDocument()
  })

  test('everything already as advised: "Applied", in the ok colour, and no Apply', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 4080', vramGb: 16, values: ALL_DLSS })
    expect(within(block()).getByText('Applied')).toBeInTheDocument()
    expect(within(block()).queryByRole('button', { name: 'Apply' })).not.toBeInTheDocument()
  })

  test('on Graphics and Upscaling, not on the other tabs', async () => {
    await open()
    expect(block()).toBeInTheDocument()
    await goTab(/^Upscaling/)
    expect(block()).toBeInTheDocument()
    await goTab(/^Game/)
    expect(screen.queryByTestId('recommended-block')).not.toBeInTheDocument()
    await goTab(/^Advanced/)
    expect(screen.queryByTestId('recommended-block')).not.toBeInTheDocument()
  })
})

describe('the "recommended" marks', () => {
  const mark = (id: string) => screen.queryByTestId(`advised-${id}`)?.textContent?.trim() ?? null

  test('only on the rows that differ from the advice, with the advised value', async () => {
    await open({
      gpu: 'NVIDIA GeForce RTX 4070 Laptop GPU',
      vramGb: 8,
      values: { upscaler: 'dlss', upscaler_mode: 'performance', frame_generation: '2x', frame_generator: 'dlss' },
    })
    expect(mark('console')).toBe('recommended: Series S')
    expect(mark('texture_detail')).toBeNull()
    expect(mark('frame_rate')).toBeNull()
    await goTab(/^Upscaling/)
    expect(mark('upscaler')).toBeNull()
    expect(mark('upscaler_mode')).toBe('recommended: Quality')
    expect(mark('frame_generation')).toBeNull()
    expect(mark('frame_generator')).toBeNull()
    expect(mark('reflex')).toBe('recommended: On')
  })

  test('the textures row is marked when the advice lowers them; none left after Apply', async () => {
    await open({ gpu: 'NVIDIA GeForce RTX 3050', vramGb: 6 })
    expect(mark('texture_detail')).toBe('recommended: −2 levels')
    await userEvent
      .setup()
      .click(within(screen.getByTestId('recommended-block')).getByRole('button', { name: 'Apply' }))
    await waitFor(() => expect(screen.queryAllByTestId(/^advised-/)).toHaveLength(0))
  })

  test('no Reflex mark off NVIDIA, and no mark on a row the advice does not cover', async () => {
    await open({ gpu: 'AMD Radeon RX 7900 XTX', vramGb: 24, tab: /^Upscaling/ })
    expect(mark('reflex')).toBeNull()
    expect(mark('upscaler')).toBe('recommended: FSR')
    expect(mark('upscaler_sharpening')).toBeNull()
  })
})

describe('the DLSS INT8 runtime callout', () => {
  const missing = [
    {
      id: 'dlss-int8',
      title: 'DLSS INT8',
      detail: '',
      folder: 'dlss-int8',
      status: 'Missing' as const,
      missing: [],
      mismatched: [],
    },
  ]
  const withInt8 = (boot: Parameters<NonNullable<TestBackendOptions['bootstrap']>>[0]) => {
    boot.config.launch.dlssInt8 = 'm-int8'
    return boot
  }

  test('offers to install the runtime a chosen setting needs, and installs it', async () => {
    // The install the launcher tried by itself at start failed (offline): the package is still missing.
    let online = false
    await open({
      tab: /^Upscaling/,
      commands: {
        runtimeStatus: async () => missing,
        installRuntimes: async () => {
          if (!online) throw new Error('offline')
          return missing.map((p) => ({ ...p, status: 'Verified' as const }))
        },
      },
      bootstrap: (boot) => ({ ...withInt8(boot), definitions }),
    })
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(1))
    await waitFor(() => expect(stores.runtimes.busy).toBe(false))
    expect(
      await screen.findByText('Install the DLSS INT8 Accelerator runtime to use this setting.'),
    ).toBeInTheDocument()
    online = true
    await userEvent.setup().click(screen.getByRole('button', { name: 'Install DLSS INT8 Accelerator' }))
    await waitFor(() => expect(handle.calls.installRuntimes).toHaveLength(2))
    expect(handle.calls.installRuntimes![1]![1]).toBe('dlss-int8')
  })

  test('is not there when the runtime is installed, the setting is Off (FP16) or DLSS is off', async () => {
    await open({
      tab: /^Upscaling/,
      commands: { runtimeStatus: async () => [{ ...missing[0]!, status: 'Installed' as const }] },
    })
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(screen.queryByText(/Install the DLSS INT8/)).not.toBeInTheDocument()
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
      tab: /^Upscaling/,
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
      await screen.findByText(/Install the Intel XeSS Frame Generation runtime to use this setting\./),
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
      tab: /^Upscaling/,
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
      tab: /^Upscaling/,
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
      expect(screen.getByRole('heading', { name: 'Upscaling' })).toBeInTheDocument()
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
      tab: /^Upscaling/,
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
      await user.click(within(section).getByRole('button', { name: 'Download the compatibility build (745 MB)' }))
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
    expect(within(section).getByText('Can also be switched in game, in the F1 menu.')).toBeInTheDocument()
    expect(within(section).getByText(/About 3\.4 ms per frame on an RTX 5090 in 4K/)).toBeInTheDocument()
    expect(
      within(section).getByText(/about −10 fps there \(55\.4 → 45\.8\) and −9\.5 fps on an RTX 5070 Ti/),
    ).toBeInTheDocument()
    expect(within(section).getByText(/About 1 GB of graphics memory/)).toBeInTheDocument()
    // Only a switch: no strength to choose.
    expect(within(section).queryByRole('radio')).not.toBeInTheDocument()
    expect(within(section).queryByText(/Strong/)).not.toBeInTheDocument()
    expect(within(section).getByText(/Not tested with frame generation yet/)).toBeInTheDocument()
    expect(within(section).getByText(/557 MB to download, 254 MB kept/)).toBeInTheDocument()
    expect(
      within(section).getByText(/taken from NVIDIA's RTX Remix 1\.6\.1 release; we do not redistribute it/),
    ).toBeInTheDocument()
    await waitFor(() => expect(stores.runtimes.checked).toBe(true))
    expect(handle.calls.installRuntimes ?? []).toHaveLength(0)

    const user = userEvent.setup()
    await user.click(within(section).getByRole('switch', { name: 'DLSS 5 (Neural Rendering)' }))
    expect(stores.settings.values.neural_rendering).toBe('on')
    expect('dlssNr' in stores.settings.config.launch).toBe(false)

    await user.click(within(section).getByRole('button', { name: 'Download (557 MB)' }))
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
    expect(within(section).queryByRole('button', { name: 'Download (557 MB)' })).not.toBeInTheDocument()
    const user = userEvent.setup()
    await user.click(within(section).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(handle.calls.removeRuntime).toEqual([[expect.any(String), 'dlss-nr']]))
    await waitFor(() => expect(within(section).getByRole('button', { name: 'Download (557 MB)' })).toBeInTheDocument())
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
      tab: /^Upscaling/,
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
      tab: /^Upscaling/,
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
  test('Create shortcuts in Game & Paths › Folders calls the command and says it was done', async () => {
    await open({ tab: /^Game/ })
    await userEvent.setup().click(within(rowOf('Shortcuts')).getByRole('button', { name: 'Create shortcuts' }))
    await waitFor(() => expect(handle.calls.createShortcuts).toHaveLength(1))
    expect(await screen.findByText('Shortcuts created on the Desktop and in the Start menu')).toBeInTheDocument()
  })
})

describe('Driver and cache', () => {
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
    for (const label of ['First-person view', 'HUD scale', 'Exposure (EV)']) {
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
    await user.type(within(rowOf('Texture mip bias')).getByRole('textbox'), '-0.5{Tab}')
    expect(setLaunch).toHaveBeenLastCalledWith('mipBias', -0.5)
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
    await user.click(within(rowOf('Water quality')).getByRole('combobox'))
    await user.click(screen.getByRole('option', { name: 'High' }))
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
    expect(screen.getByRole('heading', { name: 'Graphics' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Upscaling & Frame Gen' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Advanced' })).toBeInTheDocument()
    expect(screen.getByText('Frame-rate cap', { selector: 'b' })).toBeInTheDocument()
    expect(screen.getByText('Frame generation', { selector: 'b' })).toBeInTheDocument()
    expect(screen.queryByText('Ultrawide', { selector: 'b' })).not.toBeInTheDocument()
    await user.clear(screen.getByRole('searchbox', { name: 'Search settings' }))
    expect(screen.getByText('Ultrawide', { selector: 'b' })).toBeInTheDocument()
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
    await user.type(screen.getByRole('searchbox', { name: 'Search settings' }), 'ultrawide')
    const setLaunch = vi.spyOn(stores.settings, 'setLaunch')
    await user.click(within(rowOf('Ultrawide')).getByRole('switch'))
    expect(setLaunch).toHaveBeenCalledWith('ultrawide', true)
  })
})

describe("the F1 menu file under the launcher's defaults", () => {
  const values = {
    'menu_style.display_mode': 'windowed',
    'menu_style.stream_budget': '4000',
    'menu_style.mfg_unlocker': '1',
  }

  test('the display mode at its default says what F1 keeps, and a choice made here wins as before', async () => {
    await open({ values })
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
    await goTab(/^Upscaling/)
    expect(within(rowOf('MFG Unlocker')).getByRole('switch')).toBeChecked()
    expect(stores.settings.config.launch.useMfgUnlocker).toBe(false)
  })
})
