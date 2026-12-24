export interface Notice {
  id: string
  tone: 'info' | 'warn' | 'error'
  title: string
  body?: string
  /**
   * A notice pushed with the same key replaces this one (it is shown again, newest last). Without a key, a notice with
   * the same tone, title and body replaces it the same way: one "Copied", not one per click.
   */
  key?: string
  actions?: { label: string; onclick: () => void }[]
  /**
   * Called once when the notice is dismissed (its cross, `dismiss(id)`, its time out, or a full column pushing it out),
   * after it left the list. Not when a notice with its key or text replaces it.
   */
  ondismiss?: () => void
}

/** How long an information notice without a button stays; warnings, errors and notices with a button wait for the player. */
const INFO_NOTICE_MS = 6000

/**
 * The most notices in the column (the page's own cards are not counted): a new one takes the oldest information away,
 * or the oldest warning or error when every notice on screen is one.
 */
const MAX_NOTICES = 4

/** The same notice for the player: the same key, or (both without a key) the same tone, title and body. */
function sameNotice(a: Omit<Notice, 'id'>, b: Omit<Notice, 'id'>): boolean {
  if (a.key !== undefined || b.key !== undefined) return a.key === b.key
  return a.tone === b.tone && a.title === b.title && a.body === b.body
}

/** Why a notice's time out waits: the pointer is over the notice, or the focus is inside it. */
export type NoticeHold = 'pointer' | 'focus'

/** An information notice that goes by itself: its time out (null while something holds it) and what holds it. */
interface Timed {
  timer: ReturnType<typeof setTimeout> | null
  holds: NoticeHold[]
}

/** The notices on screen, newest last. The stores raise them (already translated); the shell shows them. */
export class NoticeStore {
  #items = $state<Notice[]>([])
  #next = 1
  /** The information notices on screen that go by themselves, by notice id (not shown: no reactivity). */
  #timed: Partial<Record<string, Timed>> = {}

  get items(): Notice[] {
    return this.#items
  }

  /**
   * Shows a notice; returns the id to dismiss it with. One with the same key (or, without a key, the same text) first
   * takes that notice away; past `MAX_NOTICES` the oldest information goes, else the oldest notice. An information
   * notice without a button goes by itself after `INFO_NOTICE_MS`.
   */
  push(notice: Omit<Notice, 'id'>): string {
    const id = `notice-${this.#next++}`
    const kept = this.#items.filter((n) => {
      if (!sameNotice(n, notice)) return true
      this.#stopTimer(n.id)
      return false
    })
    let all = [...kept, { ...notice, id }]
    const dropped: Notice[] = []
    while (all.length > MAX_NOTICES) {
      // Among the notices already on screen (the new one stays): information first, a warning or error only when
      // no information is left to take.
      const older = all.slice(0, -1)
      const out = older.find((n) => n.tone === 'info') ?? older[0]
      if (out === undefined) break
      dropped.push(out)
      all = all.filter((n) => n !== out)
    }
    this.#items = all
    if (notice.tone === 'info' && !notice.actions?.length) {
      this.#timed[id] = { timer: null, holds: [] }
      this.#run(id)
    }
    for (const old of dropped) {
      this.#stopTimer(old.id)
      old.ondismiss?.()
    }
    return id
  }

  dismiss(id: string): void {
    const notice = this.#items.find((n) => n.id === id)
    if (!notice) return
    this.#stopTimer(id)
    this.#items = this.#items.filter((n) => n.id !== id)
    notice.ondismiss?.()
  }

  /** Takes away the notice with this key, if it is on screen. */
  withdraw(key: string): void {
    const notice = this.#items.find((n) => n.key === key)
    if (notice) this.dismiss(notice.id)
  }

  /**
   * The player is reading the notice (the pointer is over it, or the focus inside it): an information notice does not
   * go while anything holds it. Only notices that go by themselves are held; anything else is left as it is.
   */
  hold(id: string, why: NoticeHold): void {
    const timed = this.#timed[id]
    if (!timed || timed.holds.includes(why)) return
    timed.holds.push(why)
    if (timed.timer !== null) clearTimeout(timed.timer)
    timed.timer = null
  }

  /** The pointer or the focus left the notice: once nothing holds it, it has a fresh `INFO_NOTICE_MS` to go. */
  release(id: string, why: NoticeHold): void {
    const timed = this.#timed[id]
    if (!timed || !timed.holds.includes(why)) return
    timed.holds = timed.holds.filter((hold) => hold !== why)
    if (timed.holds.length === 0) this.#run(id)
  }

  /** Stops every time out (the app is going away). */
  destroy(): void {
    for (const timed of Object.values(this.#timed)) if (timed?.timer) clearTimeout(timed.timer)
    this.#timed = {}
  }

  #run(id: string): void {
    const timed = this.#timed[id]
    if (timed) timed.timer = setTimeout(() => this.dismiss(id), INFO_NOTICE_MS)
  }

  #stopTimer(id: string): void {
    const timed = this.#timed[id]
    if (!timed) return
    if (timed.timer !== null) clearTimeout(timed.timer)
    delete this.#timed[id]
  }
}
