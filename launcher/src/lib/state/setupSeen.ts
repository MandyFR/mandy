/** The key the previous launcher kept once it had opened PC SETUP on this PC (the same WebView storage). */
export const SETUP_SEEN_KEY = 'mandy.setupSeen'

/**
 * Whether PC SETUP is still to be opened once on this PC, as the previous launcher did on its very first opening; notes
 * that it was. False after that, after the previous launcher opened it, or when the storage cannot be read or written
 * (nothing opens then).
 */
export function takeFirstSetupVisit(storage: Pick<Storage, 'getItem' | 'setItem'> = window.localStorage): boolean {
  try {
    if (storage.getItem(SETUP_SEEN_KEY) === '1') return false
    storage.setItem(SETUP_SEEN_KEY, '1')
    return true
  } catch {
    return false
  }
}
