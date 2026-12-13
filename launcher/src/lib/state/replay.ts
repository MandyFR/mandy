// Feeds recorded `process-status` events through `reduceRun`, the reducer the app's run store uses, so a recorded
// session (see backend/record.ts) can be checked against the states the player would have seen.

import type { ProcessStatus } from '../backend/types'
import { reduceRun, type RunState } from './run'

export interface Replay {
  state: RunState
  /** The kind of the start state, then each change of kind (the fixtures' `kinds`). */
  kinds: RunState['kind'][]
}

export function replayStatuses(statuses: readonly ProcessStatus[], from: RunState = { kind: 'ready' }): Replay {
  let state = from
  const kinds: RunState['kind'][] = [state.kind]
  for (const status of statuses) {
    state = reduceRun(state, { type: 'status', status })
    if (kinds[kinds.length - 1] !== state.kind) kinds.push(state.kind)
  }
  return { state, kinds }
}
