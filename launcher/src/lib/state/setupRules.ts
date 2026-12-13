import type { Paths } from '../backend/types'

/** The paths first-run cannot go on without, in the order the setup asks for them. */
export const REQUIRED_PATHS: readonly (keyof Paths)[] = ['gameDir', 'leonidaExe']

/**
 * The folders the game writes to (the backend gives both a default): one the backend refuses locks PLAY too, legacy
 * `requiredKeys`. They are set in SETTINGS › Game & Paths, not in the first-run steps.
 */
export const WRITTEN_FOLDERS: readonly (keyof Paths)[] = ['dataDir', 'cacheDir']

/** The saved paths asked about at every start (legacy `refreshReady`). */
export const CHECKED_AT_START: readonly (keyof Paths)[] = [...REQUIRED_PATHS, ...WRITTEN_FOLDERS]

/**
 * The first-run blockers: the game folder or leonida.exe empty, or refused by the backend (`pathErrors` holds its
 * messages), then the data or cache folder refused. Spaces and non-ASCII characters in a path are no problem by
 * themselves.
 */
export function setupProblems(paths: Paths, pathErrors: Partial<Record<keyof Paths, string>>): (keyof Paths)[] {
  return [
    ...REQUIRED_PATHS.filter((key) => paths[key].trim() === '' || Boolean(pathErrors[key])),
    ...WRITTEN_FOLDERS.filter((key) => Boolean(pathErrors[key])),
  ]
}
