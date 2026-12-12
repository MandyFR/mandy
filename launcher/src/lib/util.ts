// Small helpers the stores, the backend layer and the pages share.

/** The text of what a promise rejected with or a call threw: a string as it is, an Error's message, else `String()`. */
export function messageOf(error: unknown): string {
  if (typeof error === 'string') return error
  if (error instanceof Error) return error.message
  return String(error)
}

const pad = (n: number): string => String(n).padStart(2, '0')

/** HH:MM:SS of a time (ms since the epoch), in local time: a console line's arrival. */
export function clock(at: number): string {
  const d = new Date(at)
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}
