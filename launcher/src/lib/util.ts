// Small helpers the stores, the backend layer and the pages share.

/** The text of what a promise rejected with or a call threw: a string as it is, an Error's message, else `String()`. */
export function messageOf(error: unknown): string {
  if (typeof error === 'string') return error
  if (error instanceof Error) return error.message
  return String(error)
}

const pad = (n: number): string => String(n).padStart(2, '0')

/**
 * The page is shown by WebKitGTK: the launcher runs on Linux. Read from the page's own user agent, known at once. Some
 * distributions put their name in it: `X11; Ubuntu; Linux x86_64`.
 */
export const onLinux = (): boolean => /X11;.* Linux/.test(navigator.userAgent)

/** The same for WebKit on a Mac. The game has one engine there, the native one, whatever else is known of it. */
export const onMac = (): boolean => /\(Macintosh;/.test(navigator.userAgent)

/**
 * Puts `text` on the clipboard. The Clipboard API first; when the webview refuses it (WebKitGTK on Linux denies it
 * outside a direct user gesture, e.g. after an await), a hidden text area and `execCommand('copy')`, which it allows.
 * Rejects with the first error when both fail.
 */
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
    return
  } catch (error) {
    if (typeof document === 'undefined' || !legacyCopy(text)) throw error
  }
}

function legacyCopy(text: string): boolean {
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.opacity = '0'
  document.body.appendChild(area)
  area.select()
  try {
    return document.execCommand('copy')
  } catch {
    return false
  } finally {
    area.remove()
  }
}

/** HH:MM:SS of a time (ms since the epoch), in local time: a console line's arrival. */
export function clock(at: number): string {
  const d = new Date(at)
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}
