import { describe, expect, test } from 'vitest'
import type { Paths } from '../backend/types'
import { setupProblems } from './setupRules'

const PATHS: Paths = {
  gameDir: 'C:\\Jeux\\The game — copie',
  leonidaExe: 'C:\\Jeux\\The game — copie\\leonida.exe',
  dataDir: '',
  cacheDir: '',
  shaderReplace: '',
  winePrefix: '',
  protonPath: '',
}

describe('setupProblems', () => {
  test('an empty game folder blocks the first run', () => {
    expect(setupProblems({ ...PATHS, gameDir: '' }, {})).toEqual(['gameDir'])
  })

  test('a leonida.exe path the backend refused is listed', () => {
    expect(setupProblems(PATHS, { leonidaExe: 'not found' })).toEqual(['leonidaExe'])
  })

  test('both missing give both, game folder first', () => {
    expect(setupProblems({ ...PATHS, gameDir: '', leonidaExe: '' }, {})).toEqual(['gameDir', 'leonidaExe'])
  })

  test('a path with spaces and non-ASCII characters and no error is fine', () => {
    expect(setupProblems(PATHS, {})).toEqual([])
  })

  test('empty data and cache folders, and errors on the optional paths, do not block', () => {
    expect(setupProblems(PATHS, { shaderReplace: 'bad' })).toEqual([])
  })

  test('a data or cache folder the backend refused blocks too, after the two required ones (legacy requiredKeys)', () => {
    expect(setupProblems(PATHS, { cacheDir: 'read-only', dataDir: 'unreadable' })).toEqual(['dataDir', 'cacheDir'])
    expect(setupProblems({ ...PATHS, gameDir: '' }, { cacheDir: 'read-only' })).toEqual(['gameDir', 'cacheDir'])
  })
})
