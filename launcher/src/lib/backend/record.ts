// Dev-only recording of the backend's `process-status` events: open a dev build with `?record=1` and every status is
// written to the webview console as one `[record] {json}` line (the payload as received, plus `t`, the milliseconds
// since the recording started). Copy the console, run it through `parseRecordedStatuses`, and the statuses of a real
// session become a test fixture. `loadBackend` imports this module only when `import.meta.env.DEV` is true, so a
// production bundle holds none of it.

import type { Events, Unlisten } from './events'
import type { ProcessStatus } from './types'

export const RECORD_PREFIX = '[record] '

export interface RecordOptions {
  /** The dev-build flag; `import.meta.env.DEV` when omitted. */
  dev?: boolean
  /** The page's query string; `window.location.search` when omitted. */
  search?: string
  /** A millisecond clock; `performance.now` when omitted. */
  now?: () => number
  /** Where a line goes; `console.info` when omitted. */
  log?: (line: string) => void
}

/** True only in a dev build whose query string has `record=1`. */
export function recordingRequested(search: string, dev: boolean): boolean {
  return dev && new URLSearchParams(search).get('record') === '1'
}

/**
 * `events` with `onProcessStatus` wrapped to log each status; `events` itself when recording is not requested. The
 * wrapper holds ONE subscription to the real event, opened by the first handler and released when the last one leaves,
 * and fans each status out to its handlers: the app subscribes more than once, and a line per listener would record
 * every status several times.
 */
export function recordProcessStatuses(events: Events, options: RecordOptions = {}): Events {
  const dev = options.dev ?? import.meta.env.DEV
  const search = options.search ?? window.location.search
  if (!recordingRequested(search, dev)) return events
  const now = options.now ?? (() => performance.now())
  const log = options.log ?? ((line: string) => console.info(line))
  const startedAt = now()

  // One entry per subscription, so the same function subscribed twice is two listeners.
  const listeners = new Set<{ handler: (status: ProcessStatus) => void }>()
  let real: Promise<Unlisten> | null = null

  const fanOut = (status: ProcessStatus): void => {
    try {
      log(`${RECORD_PREFIX}${JSON.stringify({ ...status, t: Math.round(now() - startedAt) })}`)
    } catch {
      // A recorder that fails must never keep the app from its statuses.
    }
    // Each listener on its own, as separate subscriptions would be: one that throws does not starve the next, and its
    // error is thrown again outside the loop so it still reaches the console and the error handlers.
    for (const listener of [...listeners]) {
      try {
        listener.handler(status)
      } catch (error) {
        setTimeout(() => {
          throw error
        })
      }
    }
  }

  const release = (): void => {
    const subscription = real
    real = null
    void subscription?.then(
      (off) => off(),
      () => {},
    )
  }

  return {
    ...events,
    onProcessStatus: async (handler) => {
      const listener = { handler }
      listeners.add(listener)
      const subscription = (real ??= events.onProcessStatus(fanOut))
      try {
        await subscription
      } catch (error) {
        listeners.delete(listener)
        if (real === subscription) real = null
        throw error
      }
      return () => {
        if (!listeners.delete(listener)) return
        if (listeners.size === 0) release()
      }
    },
  }
}

function isStatus(value: unknown): value is ProcessStatus & { t?: unknown } {
  if (typeof value !== 'object' || value === null) return false
  const v = value as Record<string, unknown>
  return typeof v.kind === 'string' && typeof v.active === 'boolean' && typeof v.message === 'string'
}

/**
 * The statuses in pasted console text, in order, without `t`. A line counts when `[record] ` is followed by a JSON
 * status; whatever the console put before the prefix (a source:line tag) and every other line is ignored.
 */
export function parseRecordedStatuses(text: string): ProcessStatus[] {
  const statuses: ProcessStatus[] = []
  for (const line of text.split(/\r?\n/)) {
    const at = line.indexOf(RECORD_PREFIX)
    if (at < 0) continue
    let value: unknown
    try {
      value = JSON.parse(line.slice(at + RECORD_PREFIX.length))
    } catch {
      continue
    }
    if (!isStatus(value)) continue
    const status: Record<string, unknown> = { ...value }
    delete status.t
    statuses.push(status as unknown as ProcessStatus)
  }
  return statuses
}
