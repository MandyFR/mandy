// Counts how many people play Mandy, by version, and writes it in the names of a few Discord channels.
//
// The launcher sends `{"v": "2.2.0", "last": "2026-12-21"}` when a game starts and every ten minutes while it runs:
// its version, and the last day this relay counted it under (left out the first time). The answer is the day it is
// counted under now. Nothing tells one player from another: who plays now is the number of messages of the last ten
// minutes, and a day's players are the messages whose `last` is another day.
//
// A sender's address is held in memory for at most ten minutes, to refuse floods, and is never written or logged.

import { MAX_REPORT, Reports, readReport } from './reports.js'

const PLAY = '/v1/play'
const REPORT = '/v1/report'
const MAX_BODY = 128
/** The launcher's own interval, in minutes: what "now" covers. */
export const EVERY = 10
/** Messages one address may send in that time (a household, a school), and all of them together. */
const PER_ADDRESS = 30
const PER_WINDOW = 20_000
const WINDOW = EVERY * 60_000
/** How often addresses with no plays left in the window are dropped from memory. */
const PRUNE_EVERY = 60_000
/** How often the names are written again while somebody plays: Discord takes two new names in ten minutes a channel. */
const REFRESH_MS = 10 * 60_000
const FIRST_REFRESH_MS = 20_000
const MAX_VERSIONS = 40
const KEPT_DAYS = 400

const VERSION = /^\d{1,2}\.\d{1,2}\.\d{1,3}$/
const DAY = /^\d{4}-\d{2}-\d{2}$/
const CHANNEL = /^\d{17,20}$/
const DISCORD = 'https://discord.com/api/v10/channels/'

const answer = (status, body) =>
  new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
  })

/** What the launcher sent, or null for anything else. */
export function readPlay(text) {
  if (text.length > MAX_BODY) return null
  let play
  try {
    play = JSON.parse(text)
  } catch {
    return null
  }
  if (typeof play !== 'object' || play === null || typeof play.v !== 'string' || !VERSION.test(play.v)) return null
  const last = play.last ?? null
  if (last !== null && (typeof last !== 'string' || !DAY.test(last))) return null
  return { version: play.v, last }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url)
    const report = url.pathname === REPORT
    if (!report && url.pathname !== PLAY) return answer(404)
    if (request.method !== 'POST') return answer(405)
    if (Number(request.headers.get('content-length') ?? 0) > (report ? 2 * MAX_REPORT : MAX_BODY)) return answer(413)
    const text = await request.text()
    const read = report ? readReport(text) : readPlay(text)
    if (!read) return answer(400)
    const counts = env.COUNTS.get(env.COUNTS.idFromName('all'))
    return counts.fetch(report ? 'https://counts/report' : 'https://counts/', {
      method: 'POST',
      body: JSON.stringify({ ...read, from: request.headers.get('cf-connecting-ip') ?? '' }),
    })
  },
}

/** The day `at` falls on in `zone`, as 2026-12-22. */
export function dayOf(at, zone) {
  return new Intl.DateTimeFormat('en-CA', { timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(at)
}

/** One object holds every count. */
export class Counts {
  constructor(ctx, env) {
    this.storage = ctx.storage
    this.sql = ctx.storage.sql
    this.env = env
    this.zone = env.TIME_ZONE || 'Europe/Paris'
    this.now = () => Date.now()
    this.send = (url, init) => fetch(url, init)
    this.senders = { all: [], head: 0, by: new Map(), pruned: 0, last: 0 }
    this.sql.exec('CREATE TABLE IF NOT EXISTS minutes (minute INTEGER PRIMARY KEY, plays INTEGER NOT NULL)')
    this.sql.exec(
      'CREATE TABLE IF NOT EXISTS days (day TEXT, version TEXT, players INTEGER NOT NULL, PRIMARY KEY (day, version)) WITHOUT ROWID',
    )
    this.sql.exec('CREATE TABLE IF NOT EXISTS kept (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID')
    this.reports = new Reports(
      this.sql,
      env,
      () => this.now(),
      (url, init) => this.send(url, init),
    )
  }

  kept(key) {
    return this.sql.exec('SELECT value FROM kept WHERE key = ?', key).toArray()[0]?.value
  }

  keep(key, value) {
    this.sql.exec('INSERT INTO kept VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value', key, String(value))
  }

  /** Whether `from` may still send in the last ten minutes. */
  allowed(from, at) {
    const cutoff = at - WINDOW
    const senders = this.senders
    // Every accepted play expires at its own timestamp; there is no wholesale reset.
    if (at < senders.last) {
      // An earlier clock leaves the queue out of order, so rebuild it from the cutoff.
      senders.all = senders.all.slice(senders.head).filter(t => t > cutoff)
      senders.head = 0
    } else {
      while (senders.head < senders.all.length && senders.all[senders.head] <= cutoff) senders.head++
      if (senders.head === senders.all.length) {
        senders.all.length = 0
        senders.head = 0
      } else if (senders.head > 1024 && senders.head * 2 > senders.all.length) {
        senders.all.splice(0, senders.head)
        senders.head = 0
      }
    }
    if (at - senders.pruned >= PRUNE_EVERY) {
      for (const [address, stamps] of senders.by) if (!stamps.some(t => t > cutoff)) senders.by.delete(address)
      senders.pruned = at
    }
    const stamps = (senders.by.get(from) ?? []).filter(t => t > cutoff)
    if (stamps.length >= PER_ADDRESS || senders.all.length - senders.head >= PER_WINDOW) return false
    stamps.push(at)
    senders.by.set(from, stamps)
    senders.all.push(at)
    senders.last = at
    return true
  }

  async fetch(request) {
    if (new URL(request.url).pathname === '/report') {
      const { from, ...report } = await request.json()
      try {
        const { status, number } = await this.reports.take(report, from)
        return answer(status, number && { number })
      } catch (error) {
        console.error(`report: ${error?.name ?? 'error'}`)
        return answer(503)
      }
    }
    const { version, last, from } = await request.json()
    const at = this.now()
    if (!this.allowed(from, at)) return answer(429)
    const day = dayOf(at, this.zone)
    this.sql.exec(
      'INSERT INTO minutes VALUES (?, 1) ON CONFLICT (minute) DO UPDATE SET plays = plays + 1',
      Math.floor(at / 60_000),
    )
    if (last !== day) this.countPlayer(day, version)
    if ((await this.storage.getAlarm()) === null) await this.storage.setAlarm(at + FIRST_REFRESH_MS)
    return answer(200, { day })
  }

  countPlayer(day, version) {
    const known = this.sql.exec('SELECT version FROM days WHERE day = ?', day).toArray()
    // Made-up versions do not fill the table.
    if (known.length >= MAX_VERSIONS && !known.some(k => k.version === version)) return
    this.sql.exec(
      'INSERT INTO days VALUES (?, ?, 1) ON CONFLICT (day, version) DO UPDATE SET players = players + 1',
      day,
      version,
    )
  }

  numbers(at) {
    const since = Math.floor(at / 60_000) - EVERY
    return {
      playing: this.sql.exec('SELECT SUM(plays) AS n FROM minutes WHERE minute > ?', since).toArray()[0].n ?? 0,
      versions: this.sql
        .exec('SELECT version, players FROM days WHERE day = ? ORDER BY players DESC, version DESC', dayOf(at, this.zone))
        .toArray(),
    }
  }

  async alarm() {
    const at = this.now()
    const numbers = this.numbers(at)
    this.sql.exec('DELETE FROM minutes WHERE minute <= ?', Math.floor(at / 60_000) - EVERY)
    this.sql.exec('DELETE FROM days WHERE day < ?', dayOf(at - KEPT_DAYS * 86_400_000, this.zone))
    let wait = REFRESH_MS
    let shown = false
    try {
      const left = await this.show(names(numbers))
      wait = Math.max(wait, left.wait)
      shown = left.shown
    } catch (error) {
      // Discord away: the next round says it again. Only the kind is logged, never what was sent with the token.
      console.error(`discord: ${error?.name ?? 'error'}`)
    }
    // With nobody left the name says 0 and rests until the next game.
    if (numbers.playing > 0 || !shown) await this.storage.setAlarm(at + wait)
  }

  /** Gives the channels their names, the ones that changed. Whether all took theirs, and how long Discord asks to wait. */
  async show(wanted) {
    const token = this.env.DISCORD_BOT_TOKEN
    if (!token) throw new TypeError('no DISCORD_BOT_TOKEN')
    let shown = true
    for (const [what, name] of Object.entries(wanted)) {
      const channel = this.env[`CHANNEL_${what}`] ?? ''
      if (!CHANNEL.test(channel) || this.kept(`name ${channel}`) === name) continue
      const response = await this.send(DISCORD + channel, {
        method: 'PATCH',
        headers: { authorization: `Bot ${token}`, 'content-type': 'application/json' },
        body: JSON.stringify({ name }),
      })
      if (response.status === 429) return { shown: false, wait: await waitOf(response) }
      if (response.ok) {
        this.keep(`name ${channel}`, name)
      } else {
        shown = false
        console.error(`discord: ${response.status} for ${what}`)
      }
    }
    return { shown, wait: 0 }
  }
}

/** What a 429 asks for, in milliseconds. */
async function waitOf(response) {
  const { retry_after: seconds } = await response.json().catch(() => ({}))
  return Math.min(Number(seconds) || 60, 3600) * 1000
}

const number = n => new Intl.NumberFormat('en-US').format(n)

/** The name of each channel: `CHANNEL_PLAYING` and so on hold which one it is. */
export function names({ playing, versions }) {
  const today = versions.reduce((sum, v) => sum + v.players, 0)
  const said = { PLAYING: `Playing now: ${number(playing)}`, TODAY: `Players today: ${number(today)}` }
  // (Nobody yet today: yesterday's versions stay.)
  if (today > 0) {
    const [first] = versions
    const share = Math.round((100 * first.players) / today)
    said.VERSION = `${first.version}: ${share}%`
    said.OTHERS = `Other versions: ${100 - share}%`
  }
  return said
}
