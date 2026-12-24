import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { createCommands, type Commands, type InvokeFn } from './commands'
import { createDialogs, type Dialogs } from './dialogs'
import { createEvents, type Events, type ListenFn } from './events'
import { createWindowControls, type WindowControls } from './window'

export type { Commands, InvokeFn } from './commands'
export { BackendError, COMMAND_NAMES, createCommands } from './commands'
export type { Dialogs } from './dialogs'
export type { Events, ListenFn, Unlisten } from './events'
export { EVENT_NAMES, createEvents } from './events'
export type { WindowControls } from './window'
export * from './types'

export interface Backend {
  commands: Commands
  events: Events
  window: WindowControls
  dialogs: Dialogs
}

const tauriInvoke: InvokeFn = (command, args) => invoke(command, args)
const tauriListen: ListenFn = <T>(event: string, handler: (payload: T) => void) =>
  listen<T>(event, (e) => handler(e.payload))

function createTauriBackend(): Backend {
  return {
    commands: createCommands(tauriInvoke),
    events: createEvents(tauriListen),
    window: createWindowControls(),
    dialogs: createDialogs(),
  }
}

/** Tauri when the webview has its internals; the mock in `--mode mock` (a dynamic import, so the production bundle
 * holds no mock code); otherwise an error. */
export async function loadBackend(): Promise<Backend> {
  return withStatusRecording(await openBackend())
}

/** `?record=1` logs the process statuses (see record.ts). The dynamic import sits behind a build-time constant, so the
 * production bundle holds no recorder. */
async function withStatusRecording(backend: Backend): Promise<Backend> {
  if (!import.meta.env.DEV) return backend
  const { recordProcessStatuses } = await import('./record')
  return { ...backend, events: recordProcessStatuses(backend.events) }
}

async function openBackend(): Promise<Backend> {
  if ('__TAURI_INTERNALS__' in window) return createTauriBackend()
  if (import.meta.env.MODE === 'mock') {
    const { createMockBackend, scenarioFromSearch, gpuFromSearch, langFromSearch, modsFromSearch } =
      await import('./mock/mockBackend')
    const search = window.location.search
    return createMockBackend(scenarioFromSearch(search), {
      gpu: gpuFromSearch(search),
      lang: langFromSearch(search),
      mods: modsFromSearch(search),
    })
  }
  throw new Error('No Tauri backend: run the launcher, or `pnpm dev:mock` for the mock')
}
