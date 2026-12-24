/** A notice a store raises (already translated); the app shell shows it. */
export interface StoreNotice {
  tone: 'info' | 'warn' | 'error'
  title: string
  body?: string
  /** A notice with a key replaces the one on screen with the same key (a refusal said again is not stacked). */
  key?: string
  /** Its buttons. Such a notice waits for the player. */
  actions?: { label: string; onclick: () => void }[]
}

export type Notify = (notice: StoreNotice) => void
