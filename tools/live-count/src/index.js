// Counts how many people play Mandy, by version, and keeps one Discord message up to date with it.
//
// The launcher sends `{"v": "2.2.0", "last": "2026-12-21"}` when a game starts and every ten minutes while it runs:
// its version, and the last day this relay counted it under (left out the first time). The answer is the day it is
// counted under now. Nothing tells one player from another: who plays now is the number of messages of the last ten
// minutes, and a day's players are the messages whose `last` is another day.
//
// A sender's address is held in memory for at most ten minutes, to refuse floods, and is never written or logged.

const PATH = '/v1/play'
const MAX_BODY = 128
/** The launcher's own interval, in minutes: what "now" covers. */
export const EVERY = 10
/** Messages one address may send in that time (a household, a school), and all of them together. */
const PER_ADDRESS = 30
const PER_WINDOW = 20_000
/** How often Discord's message is written again while somebody plays. */
const REFRESH_MS = 5 * 60_000
const FIRST_REFRESH_MS = 20_000
const MAX_VERSIONS = 40
const KEPT_DAYS = 400

const VERSION = /^\d{1,2}\.\d{1,2}\.\d{1,3}$/
const DAY = /^\d{4}-\d{2}-\d{2}$/
const WEBHOOK = /^https:\/\/(?:\w+\.)?discord\.com\/api\/webhooks\/\d+\/[\w-]+$/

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
    if (url.pathname !== PATH) return answer(404)
    if (request.method !== 'POST') return answer(405)
    if (Number(request.headers.get('content-length') ?? 0) > MAX_BODY) return answer(413)
    const play = readPlay(await request.text())
    if (!play) return answer(400)
    const counts = env.COUNTS.get(env.COUNTS.idFromName('all'))
    return counts.fetch('https://counts/', {
      method: 'POST',
      body: JSON.stringify({ ...play, from: request.headers.get('cf-connecting-ip') ?? '' }),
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
    this.senders = { since: 0, all: 0, by: new Map() }
    this.sql.exec('CREATE TABLE IF NOT EXISTS minutes (minute INTEGER PRIMARY KEY, plays INTEGER NOT NULL)')
    this.sql.exec(
      'CREATE TABLE IF NOT EXISTS days (day TEXT, version TEXT, players INTEGER NOT NULL, PRIMARY KEY (day, version)) WITHOUT ROWID',
    )
    this.sql.exec('CREATE TABLE IF NOT EXISTS kept (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID')
  }

  kept(key) {
    return this.sql.exec('SELECT value FROM kept WHERE key = ?', key).toArray()[0]?.value
  }

  keep(key, value) {
    this.sql.exec('INSERT INTO kept VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value', key, String(value))
  }

  /** Whether `from` may still send in this window. */
  allowed(from, at) {
    if (at - this.senders.since >= EVERY * 60_000) this.senders = { since: at, all: 0, by: new Map() }
    const sent = (this.senders.by.get(from) ?? 0) + 1
    if (sent > PER_ADDRESS || this.senders.all >= PER_WINDOW) return false
    this.senders.by.set(from, sent)
    this.senders.all += 1
    return true
  }

  async fetch(request) {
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
    try {
      wait = Math.max(wait, await this.show(message(numbers, at)))
    } catch (error) {
      // Discord away: the next round says it again. The address of the webhook is a secret: only the kind is logged.
      console.error(`discord: ${error?.name ?? 'error'}`)
    }
    // With nobody left the message says 0 and rests until the next game.
    if (numbers.playing > 0) await this.storage.setAlarm(at + wait)
  }

  /** Writes our message again, or posts it when there is none. How long Discord asks to wait, in milliseconds. */
  async show(body) {
    const webhook = this.env.DISCORD_WEBHOOK ?? ''
    if (!WEBHOOK.test(webhook)) throw new TypeError('DISCORD_WEBHOOK is not a Discord webhook')
    const init = method => ({ method, headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
    const id = this.kept('message')
    if (id) {
      const edited = await this.send(`${webhook}/messages/${id}`, init('PATCH'))
      if (edited.status !== 404) return waitOf(edited)
      // Somebody deleted it.
    }
    const posted = await this.send(`${webhook}?wait=true`, init('POST'))
    if (posted.ok) this.keep('message', (await posted.json()).id)
    return waitOf(posted)
  }
}

async function waitOf(response) {
  if (response.status !== 429) return 0
  const { retry_after: seconds } = await response.json().catch(() => ({}))
  return Math.min(Number(seconds) || 60, 3600) * 1000
}

const number = n => new Intl.NumberFormat('fr-FR').format(n)

/** What Discord shows. */
export function message({ playing, versions }, at) {
  const today = versions.reduce((sum, v) => sum + v.players, 0)
  const lines = [`En jeu maintenant : **${number(playing)}**`, `Joueurs aujourd'hui : **${number(today)}**`]
  const share = (name, n) => `${name} : ${number(n)} (${Math.round((100 * n) / today)} %)`
  const named = versions.slice(0, 5).map(v => share(v.version, v.players))
  const others = versions.slice(5).reduce((sum, v) => sum + v.players, 0)
  if (others > 0) named.push(share('Autres versions', others))
  if (named.length > 0) lines.push('', ...named)
  return {
    embeds: [
      {
        title: 'Mandy en direct',
        description: lines.join('\n'),
        color: 0xf9488c,
        footer: { text: 'À partir de la 2.2.0' },
        timestamp: new Date(at).toISOString(),
      },
    ],
    allowed_mentions: { parse: [] },
  }
}
