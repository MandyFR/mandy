import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import type { ProcessStatus } from '../backend/types'
import { i18n, t } from '../i18n/index.svelte'
import { statusChip } from './chip'
import { processStatus } from './fixtures/testBackend'
import { playScreen, type PlayScreen } from './playScreen'
import { reduceRun, type RunState } from './run'
import { testConfig } from './fixtures/testConfig'
import {
  compileFraction,
  crashBody,
  crashMinutes,
  compileSteps,
  headlineId,
  mmss,
  neverOpened,
  notOpacity,
  quickSummary,
  recommendFailureBody,
  resolutionLabel,
  shownRun,
  stepProgress,
} from './playView'

beforeEach(() => i18n.setLang('en'))

function preparing(step: 'shaders' | 'pipelines', done: number | null, total: number | null): RunState {
  return { kind: 'preparing', step, done, total, secondsLeft: null, note: null }
}

describe('headlineId', () => {
  const cases: [PlayScreen, string][] = [
    ['ready', 'play.headline.ready'],
    ['update-ready', 'play.headline.ready'],
    ['failed', 'play.headline.ready'],
    ['first-start', 'play.headline.not_ready'],
    ['new-driver', 'play.headline.not_ready'],
    ['may-compile', 'play.headline.ready'],
    ['compiling-shaders', 'play.headline.not_ready'],
    ['compiling-pipelines', 'play.headline.not_ready'],
    ['starting', 'play.headline.starting'],
    ['playing', 'play.headline.playing'],
    ['first-run', 'play.headline.welcome'],
    ['stopping', 'play.headline.stopping'],
  ]
  test.each(cases)('%s gives %s', (screen, id) => {
    expect(headlineId(screen)).toBe(id)
  })

  test('every one of the 12 screens is covered', () => {
    expect(cases).toHaveLength(12)
    expect(new Set(cases.map(([screen]) => screen)).size).toBe(12)
  })
})

describe('compileSteps', () => {
  test('a new driver compiles the pipelines only', () => {
    expect(compileSteps('new_driver')).toBe(1)
  })
  test.each(['not_prepared', 'prepared', 'unknown'] as const)('%s compiles two steps', (state) => {
    expect(compileSteps(state)).toBe(2)
  })
})

describe('stepProgress and compileFraction', () => {
  test('null when nothing is compiling', () => {
    expect(stepProgress({ kind: 'ready' }, 2)).toBeNull()
    expect(stepProgress({ kind: 'playing' }, 2)).toBeNull()
  })
  test('the shaders are step 0 and the pipelines step 1 of two', () => {
    expect(stepProgress(preparing('shaders', 50, 100), 2)).toEqual({ step: 0, fraction: 0.5 })
    expect(stepProgress(preparing('pipelines', 25, 100), 2)).toEqual({ step: 1, fraction: 0.25 })
  })
  test('the pipelines are step 0 of one when the shaders are kept', () => {
    expect(stepProgress(preparing('pipelines', 25, 100), 1)).toEqual({ step: 0, fraction: 0.25 })
  })
  test('an unknown total counts as 0 for the step and as unknown for the button', () => {
    expect(stepProgress(preparing('shaders', null, null), 2)).toEqual({ step: 0, fraction: 0 })
    expect(compileFraction(preparing('shaders', null, null))).toBeNull()
  })
  test('on a Mac the bar goes by the time: how many are made says nothing of it, the large ones go first', () => {
    const run = { ...preparing('pipelines', 5795, 91243), share: 610 } as RunState
    expect(compileFraction(run)).toBe(0.61)
    expect(compileFraction({ ...run, total: 0 } as RunState)).toBe(1)
  })
  test('a step with nothing to do (0 of 0: every pipeline made before) is complete', () => {
    expect(compileFraction(preparing('pipelines', 0, 0))).toBe(1)
    expect(stepProgress(preparing('pipelines', 0, 0), 2)).toEqual({ step: 1, fraction: 1 })
  })
  test('the fraction stays between 0 and 1', () => {
    expect(stepProgress(preparing('shaders', 200, 100), 2)?.fraction).toBe(1)
    expect(compileFraction(preparing('shaders', 50, 100))).toBe(0.5)
  })
})

describe('notOpacity', () => {
  test('step 1 of 2 at 46 % is about 0.862 (INVENTORY 4)', () => {
    expect(notOpacity(preparing('shaders', 12191, 26503), 2)).toBeCloseTo(0.862, 3)
  })
  test('step 2 of 2 at 43 % is about 0.571', () => {
    expect(notOpacity(preparing('pipelines', 40468, 94112), 2)).toBeCloseTo(0.571, 3)
  })
  test('the only step of one fades from 1 to 0.4', () => {
    expect(notOpacity(preparing('pipelines', 0, 100), 1)).toBeCloseTo(1, 5)
    expect(notOpacity(preparing('pipelines', 100, 100), 1)).toBeCloseTo(0.4, 5)
  })
  test('outside a compile the word is fully drawn', () => {
    expect(notOpacity({ kind: 'ready' }, 2)).toBe(1)
  })
})

// A new driver's PLAY in the shape process.rs gives it (made-up counts). The game goes over its translated shaders
// first, but a new driver keeps them (their cache key follows the translator, not the driver), so it only reads them
// back; then it compiles the pipelines.
describe('a new driver’s compile: one step, Pipelines', () => {
  const statuses: ProcessStatus[] = [
    processStatus({ message: 'Starting Play' }),
    processStatus({ message: "@note The pipeline list's precompile runs again (made here for another driver)." }),
    processStatus({ message: '@shaders 3', done: 400, total: 1000 }),
    processStatus({ message: '@shaders 0', done: 1000, total: 1000 }),
    processStatus({ message: '@pipelines 0', done: 0, total: 2000 }),
    processStatus({ message: '@pipelines 30', done: 1000, total: 2000 }),
  ]

  /** For each status: the chip's text, the step under way and the "(Not)" opacity, as PLAY shows them. */
  function shown(prepare: 'new_driver' | 'not_prepared'): [string, number | null, number][] {
    let state: RunState = { kind: 'starting' }
    return statuses.map((status) => {
      state = reduceRun(state, { type: 'status', status })
      const run = shownRun(state, prepare)
      const screen = playScreen({ setupDone: true, run, prepare, update: 'idle', saving: false })
      const steps = compileSteps(prepare)
      return [
        statusChip(screen, run, null).text,
        stepProgress(run, steps)?.step ?? null,
        +notOpacity(run, steps).toFixed(3),
      ]
    })
  }

  test('its shaders phase is the start of the pipelines step: no shaders chip, no fade that jumps back', () => {
    expect(shown('new_driver')).toEqual([
      ['Compiling pipelines', null, 1],
      ['Compiling pipelines', null, 1],
      ['Compiling pipelines', 0, 1],
      ['Compiling pipelines', 0, 1],
      ['Compiling pipelines · 0%', 0, 1],
      ['Compiling pipelines · 50%', 0, 0.7],
    ])
  })

  test('a first start keeps its two steps, the shaders first', () => {
    expect(shown('not_prepared').slice(2)).toEqual([
      ['Compiling shaders · 40%', 0, 0.88],
      ['Compiling shaders · 100%', 0, 0.7],
      ['Compiling pipelines · 0%', 1, 0.7],
      ['Compiling pipelines · 50%', 1, 0.55],
    ])
  })

  test('the shaders phase shows no count of its own on the one step', () => {
    const run = shownRun(preparing('shaders', 400, 1000), 'new_driver')
    expect(run).toMatchObject({ kind: 'preparing', step: 'pipelines', done: null, total: null, secondsLeft: null })
    expect(compileFraction(run)).toBeNull()
    expect(shownRun(preparing('pipelines', 5, 10), 'new_driver')).toEqual(preparing('pipelines', 5, 10))
  })
})

describe('resolutionLabel', () => {
  test('the height, not the width', () => {
    expect(resolutionLabel('2560 × 1440')).toBe('1440p')
    expect(resolutionLabel('3840 × 2160')).toBe('2160p')
  })
  test('the backend writes WxH with no spaces', () => {
    expect(resolutionLabel('1920x1080')).toBe('1080p')
    expect(resolutionLabel('5120X1440')).toBe('1440p')
  })
  test('auto is Auto, in the language', () => {
    expect(resolutionLabel('default')).toBe('Auto')
    expect(resolutionLabel('auto')).toBe('Auto')
    i18n.setLang('fr')
    expect(resolutionLabel('default')).toBe('Auto')
  })
  test('anything else stays as written', () => {
    expect(resolutionLabel('weird')).toBe('weird')
  })
})

describe('quickSummary', () => {
  const config = () => {
    const c = testConfig()
    c.launch.console = 'series-x'
    c.launch.resolution = '2560x1440'
    return c
  }

  test("the mockup's initial values", () => {
    expect(quickSummary(config(), { upscaler: 'dlss', upscaler_mode: 'quality', frame_generation: '2x' })).toBe(
      'Series X · 1440p · DLSS Quality · FG 2×',
    )
  })
  test('upscaler off reads Native and drops the mode', () => {
    expect(quickSummary(config(), { upscaler: 'off', upscaler_mode: 'quality' })).toBe('Series X · 1440p · Native')
  })
  test('frame generation off or default adds nothing', () => {
    expect(quickSummary(config(), { upscaler: 'fsr', upscaler_mode: 'balanced', frame_generation: 'off' })).toBe(
      'Series X · 1440p · FSR Balanced',
    )
    expect(quickSummary(config(), { upscaler: 'fsr', upscaler_mode: 'balanced' })).toBe(
      'Series X · 1440p · FSR Balanced',
    )
  })
  test('Series S and an automatic resolution and upscaler read Auto once', () => {
    const c = config()
    c.launch.console = 'series-s'
    c.launch.resolution = 'default'
    expect(quickSummary(c, {})).toBe('Series S · Auto · Auto')
  })
  test('the picture preset on a Series X reads PS5 Pro', () => {
    expect(quickSummary(config(), { picture_preset: 'ps5-pro', upscaler: 'dlss', upscaler_mode: 'quality' })).toBe(
      'PS5 Pro · 1440p · DLSS Quality',
    )
  })
  test('a multi-word mode is capitalised', () => {
    expect(
      quickSummary(config(), { upscaler: 'dlss', upscaler_mode: 'ultra performance', frame_generation: '4x' }),
    ).toBe('Series X · 1440p · DLSS Ultra performance · FG 4×')
  })
})

describe('mmss', () => {
  test.each([
    [754, '12:34'],
    [5, '0:05'],
    [0, '0:00'],
    [60, '1:00'],
    [3725, '62:05'],
    [-3, '0:00'],
  ])('%d is %s', (secs, text) => {
    expect(mmss(secs)).toBe(text)
  })
})

describe('the crash notice text', () => {
  const failed = (
    patch: Partial<Extract<RunState, { kind: 'failed' }>> = {},
  ): Extract<RunState, { kind: 'failed' }> => ({
    kind: 'failed',
    processKind: 'play',
    reason: 'device_lost',
    message: 'The backend says so.',
    playedSecs: 14 * 60,
    ...patch,
  })

  test('minutes only from a minute of play and only for a run that reached playing', () => {
    expect(crashMinutes(failed({ playedSecs: 14 * 60 + 59 }), true)).toBe(14)
    expect(crashMinutes(failed({ playedSecs: 60 }), true)).toBe(1)
    expect(crashMinutes(failed({ playedSecs: 59 }), true)).toBeNull()
    expect(crashMinutes(failed({ playedSecs: null }), true)).toBeNull()
    expect(crashMinutes(failed({ playedSecs: 900 }), false)).toBeNull()
  })

  test('the reason by id, then the minutes', () => {
    expect(crashBody(failed(), true)).toBe(
      'The graphics driver reset (0x887A0005). It closed after 14 minutes of play.',
    )
    expect(crashBody(failed(), false)).toBe('The graphics driver reset (0x887A0005).')
  })

  test('a lost card says why in Windows’ name for it; NVIDIA’s own compiler is told apart', () => {
    const removed = 'DXGI_ERROR_DEVICE_HUNG (0x887A0006)'
    expect(crashBody(failed({ removed }), false)).toBe(
      `The graphics driver reset (0x887A0005). Windows gives this reason: ${removed}.`,
    )
    expect(crashBody(failed({ reason: 'access_violation', nvidiaCompiler: true }), false)).toMatch(
      /^The game crashed in the shader compiler of NVIDIA’s driver, a fault known in version 621\.47\./,
    )
  })

  test('a crash inside the card’s driver names that part of it, and the fault known there comes first', () => {
    const inDriver = { reason: 'access_violation', driver: 'nvgpucomp64.dll' } as const
    expect(crashBody(failed(inDriver), false)).toMatch(
      /^The game crashed inside the graphics card’s driver \(nvgpucomp64\.dll, 0xC0000005\)\. /,
    )
    expect(crashBody(failed({ ...inDriver, nvidiaCompiler: true }), false)).toMatch(/621\.47/)
    expect(crashBody(failed({ reason: 'access_violation' }), false)).not.toMatch(/driver/)
  })

  test('Smooth Motion at work is named, before what else is known of that place', () => {
    const run = failed({ reason: 'access_violation', driver: 'nvwgf2umx.dll', nvidiaCompiler: true, smoothMotion: true })
    expect(crashBody(run, false)).toMatch(/^The game crashed in NVIDIA’s driver with Smooth Motion on/)
    expect(crashBody(run, false)).not.toMatch(/621\.47/)
  })

  test('a card lost for a picture it may not write to has advice of its own', () => {
    const removed = 'DXGI_ERROR_ACCESS_DENIED (0x887A002B)'
    const said = crashBody(failed({ removed }), false, 0x10de)
    expect(said).toMatch(/without a mod menu or an overlay/)
    expect(said).not.toMatch(/shader memory/)
  })

  test('a lost card has the advice of its maker, and no other', () => {
    const lost = (vendor?: number) => crashBody(failed(), false, vendor)
    expect(lost(0x10de)).toMatch(/PC Setup checks the shader memory/)
    expect(lost(0x1002)).toMatch(/Radeon driver/)
    expect(lost(0x8086)).toMatch(/Intel Arc driver/)
    for (const other of [undefined, 0x1414]) expect(lost(other)).toBe('The graphics driver reset (0x887A0005).')
    expect(lost(0x8086)).not.toMatch(/NVIDIA|Series S|AMD/)
    expect(crashBody(failed({ reason: 'fail_fast' }), false, 0x8086)).not.toMatch(/Arc/)
  })

  test('a lost card whose clocks are raised is told so, in the place of its maker’s advice', () => {
    const raisedClocks = '+250 / +1000 MHz'
    expect(crashBody(failed({ raisedClocks }), false, 0x10de)).toBe(
      'The graphics driver reset (0x887A0005). The card is overclocked (+250 / +1000 MHz, core and memory). Set it back to 0 first: a card that runs other games so can stop in this one.',
    )
    expect(crashBody(failed({ raisedClocks, reason: 'fail_fast' }), false, 0x10de)).not.toMatch(/overclocked/)
  })

  test('on Linux a lost card has the advice of its drivers and Proton, whatever its maker', () => {
    i18n.setLang('en')
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
    const bodies = [0x10de, 0x1002, 0x8086, undefined].map((vendor) => crashBody(failed(), false, vendor))
    const other = crashBody(failed({ reason: 'fail_fast' }), false, 0x10de)
    vi.restoreAllMocks()
    for (const body of bodies) {
      expect(body).toMatch(/Mesa\) and Proton first/)
      expect(body).not.toMatch(/shader memory|Radeon|Arc/)
    }
    expect(other).not.toMatch(/Mesa/)
  })

  test('the mods the game had loaded are named, after any reason', () => {
    const mods = ['one', 'two']
    const advice = 'Mods were loaded (one, two): try once without them first, a mod can cause this.'
    expect(crashBody(failed({ mods }), false)).toBe(`The graphics driver reset (0x887A0005). ${advice}`)
    expect(crashBody(failed({ mods, reason: 'other' }), false)).toBe(`The backend says so. ${advice}`)
    expect(crashBody(failed({ mods: [] }), false)).toBe('The graphics driver reset (0x887A0005).')
  })

  test('the mod whose code it stopped in is the one named', () => {
    const run = failed({ mods: ['one', 'two'], modAtFault: 'two', reason: 'access_violation' })
    expect(crashBody(run, false)).toBe(
      'Memory access error (0xC0000005). The game stopped in the middle of a call of the mod two: turn it off on the Mods page first, then play again.',
    )
  })

  test('a file of the game whose copy did not finish is named', () => {
    expect(crashBody(failed({ mods: [], shortFile: 'levels.rpf (20.6 / 76.2 GB)', reason: 'other' }), false)).toContain(
      'A file of your game is not complete: levels.rpf (20.6 / 76.2 GB).',
    )
  })

  test('a damaged file of the game is all that is told, whatever the run stopped on', () => {
    const damagedFile = 'a b.rpf'
    const told =
      'A file of your game is damaged: a b.rpf. In PC Setup, press “Check all files”: it shows every file that is not as it should be. Copy those again from your Xbox, then play again.'
    for (const run of [
      failed({ damagedFile }),
      failed({ damagedFile, reason: 'access_violation', driver: 'nvwgf2umx.dll', nvidiaCompiler: true }),
      failed({ damagedFile, reason: 'damaged_memory', said: 'a word', mods: ['one'], modAtFault: 'one' }),
      failed({ damagedFile, reason: 'not_responding', native: true }),
      failed({ damagedFile, reason: 'other', shortFile: 'a b.rpf (1.0 / 2.0 GB)' }),
    ]) {
      expect(crashBody(run, false, 0x1002)).toBe(told)
      expect(crashBody(run, true, 0x1002)).toBe(`${told} It closed after 14 minutes of play.`)
    }
  })

  test.each(['en', 'fr', 'de', 'es', 'pt', 'ru'] as const)(
    '%s: a damaged file is named, with the page and the button by their names',
    (lang) => {
      i18n.setLang(lang)
      const body = crashBody(failed({ damagedFile: 'a b.rpf' }), false)
      for (const word of ['a b.rpf', 'Xbox', t('nav.setup'), t('setup.files.check')]) expect(body).toContain(word)
    },
  )

  test('what the game itself gave up with comes before any general sentence', () => {
    const said = 'the disk is full'
    for (const reason of ['other', 'unsupported_gpu'] as const)
      expect(crashBody(failed({ reason, said, playedSecs: 1 }), false)).toBe('The game says: the disk is full.')
    // An older game says nothing.
    expect(crashBody(failed({ reason: 'unsupported_gpu' }), false)).toBe(
      'This graphics card does not support hardware ray tracing.',
    )
  })

  test('a leonida.exe that Windows does not start is told as that, with where to look', () => {
    const message = 'Starting leonida.exe: Access is denied. (os error 5)'
    const backend = readFileSync(join('src-tauri', 'src', 'process.rs'), 'utf8')
    expect(backend).toContain('command.spawn().context("Starting leonida.exe")')
    const run = failed({ reason: 'other', message, playedSecs: 0 })
    expect(neverOpened(run, false)).toBe(true)
    expect(crashBody(run, false)).toBe(
      'Windows did not start leonida.exe: Access is denied. It is often the antivirus, or a damaged file: look in its quarantine, or install Mandy again.',
    )
    i18n.setLang('fr')
    expect(crashBody(run, false)).toMatch(/^Windows n’a pas lancé leonida\.exe\s: Access is denied\. C’est souvent/)
  })

  test('a game that gave up before it played never opened', () => {
    expect(neverOpened(failed(), false)).toBe(false)
    expect(neverOpened(failed({ said: 'the disk is full' }), false)).toBe(true)
    expect(neverOpened(failed({ said: 'the disk is full' }), true)).toBe(false)
    expect(neverOpened(failed({ reason: 'unsupported_gpu' }), true)).toBe(true)
    expect(neverOpened(failed({ reason: 'old_processor' }), true)).toBe(true)
    expect(neverOpened(failed({ refused: true }), false)).toBe(true)
  })

  test('in French the minutes keep a no-break space', () => {
    i18n.setLang('fr')
    expect(crashBody(failed(), true)).toBe(
      'Le pilote graphique s’est réinitialisé (0x887A0005). Il s’est fermé après 14\u00a0minutes de jeu.',
    )
  })

  test('the reason "other" shows the backend’s own text, and falls back to the id without one', () => {
    expect(crashBody(failed({ reason: 'other' }), false)).toBe('The backend says so.')
    expect(crashBody(failed({ reason: 'other', message: '  ' }), false)).toBe('The game closed with an error.')
  })

  test('the reason "other" is the backend’s text in the language when its table has it (translated here, like the rest)', () => {
    i18n.setLang('fr')
    const english =
      'This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).'
    expect(crashBody(failed({ reason: 'other', message: english }), false)).toBe(
      'Ce PC a plusieurs GPU. Windows peut lancer le jeu sur le GPU intégré (très lent, ou plantages 0xC0000409).',
    )
  })

  test('a refused start without a reason says no reason was given, never a crash sentence', () => {
    const refused = failed({ reason: 'other', message: '', playedSecs: null, refused: true })
    const generic = 'No reason was given. The log may say more.'
    expect(crashBody(refused, false)).toBe(generic)
    expect(crashBody({ ...refused, message: '  \n ' }, false)).toBe(generic)
    expect(crashBody(refused, false)).not.toBe('The game closed with an error.')
    // With the backend's words, those words (as before).
    expect(crashBody({ ...refused, message: 'An operation is already running' }, false)).toBe(
      'An operation is already running',
    )
    i18n.setLang('fr')
    expect(crashBody(refused, false)).toBe('Aucune raison n’a été donnée. Le journal en dit peut-être plus.')
  })

  test('a start refused because something installs says so in the language', () => {
    const message = '[installing] Mandy is installing something: start again when it is done'
    const refused = failed({ reason: 'other', message, playedSecs: null, refused: true })
    expect(crashBody(refused, false)).toBe(
      'Mandy is installing something: an update, components or a mod. Start again when it is done.',
    )
    i18n.setLang('fr')
    expect(crashBody(refused, false)).toMatch(/^Mandy installe quelque chose\s: une mise à jour, /)
  })

  // 0xC0000409 is a fail-fast (the game ended itself at once): memory running out and the integrated GPU are common
  // causes, not certain ones. The notice names the code, gives them as causes, and says what to try.
  test('a fail-fast (0xC0000409) names its code and common causes, never a certain out of memory', () => {
    const body = (lang: 'en' | 'fr') => {
      i18n.setLang(lang)
      return crashBody(failed({ reason: 'fail_fast', playedSecs: null }), false)
    }
    expect(body('en')).toBe(
      'The game stopped on a fatal error (0xC0000409). Common causes: video or virtual memory running out, or the ' +
        'integrated GPU in use. PC Setup checks the pagefile and the GPU leonida.exe uses; Series S needs less video ' +
        'memory.',
    )
    expect(body('fr')).toBe(
      'Le jeu s’est arrêté sur une erreur fatale (0xC0000409). Causes fréquentes : mémoire vidéo ou virtuelle ' +
        'épuisée, ou GPU intégré utilisé. Configuration PC vérifie le fichier d’échange et la carte graphique utilisée ' +
        'par leonida.exe ; la Series S demande moins de mémoire vidéo.',
    )
  })

  test('on Linux a fail-fast names what PC Setup checks there', () => {
    i18n.setLang('en')
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
    const body = crashBody(failed({ reason: 'fail_fast', playedSecs: null }), false)
    vi.restoreAllMocks()
    expect(body).toContain('PC Setup checks swap and vm.max_map_count')
    expect(body).not.toContain('pagefile')
  })

  test('a shader preparation’s access violation has its own advice', () => {
    expect(crashBody(failed({ processKind: 'shaders', reason: 'access_violation', playedSecs: null }), false)).toMatch(
      /^Shader preparation crashed/,
    )
  })
})

describe('recommendFailureBody', () => {
  test('an answer stopped at the limit says so in the language', () => {
    expect(recommendFailureBody('leonida.exe recommend --apply did not answer within 20 s')).toBe(
      'leonida.exe did not answer within 20 s.',
    )
    i18n.setLang('fr')
    expect(recommendFailureBody('leonida.exe recommend --decline did not answer within 20 s')).toBe(
      'leonida.exe n’a pas répondu en 20\u00a0s.',
    )
  })

  test('a refusal keeps leonida.exe’s own line inside a translated sentence', () => {
    expect(recommendFailureBody('leonida.exe recommend --apply failed: error: settings.ini is read-only')).toBe(
      'leonida.exe said: error: settings.ini is read-only',
    )
    i18n.setLang('de')
    expect(recommendFailureBody('leonida.exe recommend --apply failed: error: settings.ini is read-only')).toBe(
      'leonida.exe meldet: error: settings.ini is read-only',
    )
  })

  test('an exit code, or a failure with nothing to say, is a translated sentence', () => {
    expect(recommendFailureBody('leonida.exe recommend --decline failed (exit code 2)')).toBe(
      'leonida.exe stopped with exit code 2.',
    )
    expect(recommendFailureBody('leonida.exe recommend --apply failed')).toBe('leonida.exe stopped with an error.')
    i18n.setLang('es')
    expect(recommendFailureBody('leonida.exe recommend --decline failed (exit code 2)')).toBe(
      'leonida.exe se detuvo con el código de salida 2.',
    )
  })

  test('any other text is the backend’s own (translated when its table has it)', () => {
    expect(recommendFailureBody('Starting leonida.exe recommend: access denied')).toBe(
      'Starting leonida.exe recommend: access denied',
    )
  })

  test('the sentences read are the ones process.rs writes (a change of wording there fails here)', () => {
    const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'process.rs'), 'utf8')
    expect(rust).toContain('"leonida.exe recommend {flag} did not answer within {} s"')
    expect(rust).toContain('"leonida.exe recommend {flag} failed: {line}"')
    expect(rust).toContain('"leonida.exe recommend {flag} failed (exit code {code})"')
    expect(rust).toContain('"leonida.exe recommend {flag} failed"')
  })
})
