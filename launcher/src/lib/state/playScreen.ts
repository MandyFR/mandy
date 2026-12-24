import type { UpdateInfo, UpdateProgress, PrepareState } from '../backend/types'
import type { RunState } from './run'

export type PlayScreen =
  | 'first-run'
  | 'update-ready'
  | 'ready'
  | 'first-start'
  | 'new-driver'
  | 'may-compile'
  | 'compiling-shaders'
  | 'compiling-pipelines'
  | 'starting'
  | 'playing'
  | 'stopping'
  | 'failed'

/** The launcher's update check (the update store of a later task imports this type from here). */
export type UpdateState =
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'up-to-date' }
  | { kind: 'available'; info: UpdateInfo }
  | { kind: 'installing'; progress: UpdateProgress | null }
  /** `silent`: Mandy's sites do not answer, which is no failure of anything. */
  | { kind: 'failed'; message: string; silent?: true }

/**
 * Which PLAY screen to show: a run in progress first, then setup, a failure, an update, the pipelines' state. The
 * launcher cannot tell (`unknown`: a new leonida.exe alone, an older launcher's record, an identity part not read): the
 * game may compile first, or not, so neither Ready nor a first start.
 */
export function playScreen(i: {
  setupDone: boolean
  run: RunState
  prepare: PrepareState
  update: UpdateState['kind']
  /** The settings are being saved before a start (`RunStore.saving`): nothing was sent to the backend yet. */
  saving: boolean
}): PlayScreen {
  switch (i.run.kind) {
    case 'preparing':
      return i.run.step === 'shaders' ? 'compiling-shaders' : 'compiling-pipelines'
    case 'starting':
      // While the settings are saved nothing runs yet, and a failed save or a stop ends the start there: Starting.
      if (i.saving) return 'starting'
      // PLAY compiles first when the pipelines are not prepared: the backend's "Starting Play" and notes come before
      // its first "@shaders"/"@pipelines", and that gap must not show Ready / Launching between "(Not) ready" and the
      // compile steps.
      if (i.prepare === 'not_prepared') return 'compiling-shaders'
      if (i.prepare === 'new_driver') return 'compiling-pipelines'
      return 'starting'
    case 'playing':
    case 'stopping':
      return i.run.kind
    case 'ready':
    case 'failed':
      break
  }
  if (!i.setupDone) return 'first-run'
  if (i.run.kind === 'failed') return 'failed'
  if (i.update === 'available') return 'update-ready'
  if (i.prepare === 'not_prepared') return 'first-start'
  if (i.prepare === 'new_driver') return 'new-driver'
  if (i.prepare === 'unknown') return 'may-compile'
  return 'ready'
}
