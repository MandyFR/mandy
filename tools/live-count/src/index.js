// Counts how many people play Mandy, by version, and writes it in the names of a few Discord channels.
//
// The launcher sends `{"v": "2.2.8", "last": "2026-12-21", "for": 60}` when a game starts and every hour while it runs
// (every ten minutes up to 2.2.7, without `for`, the minutes until it sends again):
// its version, and the last day this relay counted it under (left out the first time). The answer is the day it is
// counted under now. Nothing tells one player from another: who plays now is the number of messages that still
// hold, and a day's players are the messages whose `last` is another day.
//
// When the game ends it sends `{"stop": 1260, "for": 60}`, how many seconds ago it sent its last message and how long that one
// was to hold. A PC that is switched off says nothing: its game is counted until then.
//
// A player who asks not to be counted is told of once, by `{"refused": true}` and nothing else, and once more if they
// change their mind (`false`): how many refused, less how many came back, is how many stand by it. Only the team reads it.
//
// A sender's address is held in memory for at most ten minutes, to refuse floods, and is never written or logged.

import { MAX_REPORT, readBack, readReport, Reports, STATES } from './reports.js'
import { Watch } from './watch.js'

const PLAY = '/v1/play'
const STOP = '/v1/stop'
const REPORT = '/v1/report'
const REFUSED = '/v1/refused'
/** The team reads the reports back here, with the key `READ_KEY` holds; without that secret the page does not exist. */
const READ = '/v1/reports'
/** And, with the same key, what is behind the counts: numbers alone, never an address. */
const COUNTED = '/v1/counts'
/** For the status page: the numbers the channels say, and those of the days before, for anybody. */
const NOW = '/v1/now'
/** Where the team is with some reports, by their numbers (`?n=16,21`): their launchers ask, and the forum says it too. */
const FOLLOWED = '/v1/followed'
/** A player adds to a report they sent. */
const BACK = '/v1/back'
const NUMBERS = /^\d{1,7}(?:,\d{1,7}){0,19}$/
const MAX_BODY = 128
/** What is answered to a report, at most: a message of Discord's holds 2,000 characters. */
const MAX_ANSWER = 1500
/** Our words to a player who may send no more. */
const MAX_BANNED = 300
/** The launcher's own interval, in minutes: what "now" covers. */
export const EVERY = 10
/** What a launcher from 2.2.8 on is told to wait before it sends again, and the most one may say that it waits. The Free plan
 *  takes 100,000 requests a day: every ten minutes, 700 games at once were all of them. */
const NEXT = 60
const MOST_EVERY = 120
/** Messages are counted by slots of this long. "Now" is the slots of the last ten minutes and one more: a game sends again
 *  a few seconds late at most, and is neither missed before it does nor counted twice for long after. By whole minutes, a
 *  part of the players was gone for up to a minute in ten, and the count went up and down by itself. */
const SLOT_MS = 10_000
const SLOTS = (EVERY * 60_000) / SLOT_MS + 1
/** Messages one address may send in that time (a household, a school), and all of them together. */
const PER_ADDRESS = 30
const PER_WINDOW = 20_000
/** How often the names are written again while somebody plays: Discord takes two new names in ten minutes a channel. */
const REFRESH_MS = 10 * 60_000
const FIRST_REFRESH_MS = 20_000
const MAX_VERSIONS = 40
const REST = 'other'
const KEPT_DAYS = 400
/** The days given with the counts, at most. */
const SHOWN_DAYS = 60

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
  // How long it stands for a game: until the launcher sends again.
  const minutes = play.for ?? EVERY
  if (!Number.isInteger(minutes) || minutes < EVERY || minutes > MOST_EVERY || minutes % EVERY !== 0) return null
  return { version: play.v, last, minutes }
}

/** How long ago the game that ended was last told of, in seconds, and for how many minutes; null for anything else. */
export function readStop(text) {
  if (text.length > MAX_BODY) return null
  let said
  try {
    said = JSON.parse(text)
  } catch {
    return null
  }
  const { stop, for: minutes } = said ?? {}
  if (!Number.isInteger(minutes) || minutes <= EVERY || minutes > MOST_EVERY || minutes % EVERY !== 0) return null
  if (!Number.isInteger(stop) || stop < 0 || stop >= minutes * 60) return null
  return { stop, minutes }
}

/** Whether the player refused or came back, or null for anything else: a refusal says nothing more, so nothing more is taken. */
export function readRefused(text) {
  if (text.length > MAX_BODY) return null
  let said
  try {
    said = JSON.parse(text)
  } catch {
    return null
  }
  if (typeof said?.refused !== 'boolean' || Object.keys(said).length !== 1) return null
  return { refused: said.refused }
}

/** What is sent here, by path: its most bytes, what reads it, and where it goes in the object. */
const SENT = {
  [PLAY]: { most: MAX_BODY, read: readPlay, to: 'https://counts/' },
  [STOP]: { most: MAX_BODY, read: readStop, to: 'https://counts/stop' },
  [REFUSED]: { most: MAX_BODY, read: readRefused, to: 'https://counts/refused' },
  [REPORT]: { most: 2 * MAX_REPORT, read: readReport, to: 'https://counts/report' },
  [BACK]: { most: 2 * MAX_REPORT, read: readBack, to: 'https://counts/back' },
}

/** What `/v1/now` last said, for this long. */
const NOW_KEPT_MS = 20_000
let now = { at: 0, body: null }

/** What stands for the sender of an address: an IPv4 address itself, and of an IPv6 one its first 64 bits, which one home
 *  has whole: by the whole address, one person had as many turns as they liked. */
export function householdOf(address) {
  if (!address.includes(':') || address.includes('.')) return address
  const [head, tail] = address.toLowerCase().split('::')
  const first = head ? head.split(':') : []
  const last = tail ? tail.split(':') : []
  const zeros = tail === undefined ? [] : Array(Math.max(0, 8 - first.length - last.length)).fill('0')
  return `${[...first, ...zeros, ...last].slice(0, 4).map(part => part.replace(/^0+(?=.)/, '')).join(':')}::/64`
}

export default {
  /** Every two minutes (wrangler.toml, `crons`). */
  async scheduled(event, env) {
    await env.COUNTS.get(env.COUNTS.idFromName('all')).fetch('https://counts/watch')
  },

  async fetch(request, env) {
    const url = new URL(request.url)
    if (url.pathname === READ || url.pathname === COUNTED) {
      if (!(await holdsKey(request, env.READ_KEY))) return answer(404)
      if (url.pathname === READ && request.method === 'POST') {
        const { ban, lift = false, done, say = '', state, version, copy = false } = (await request.json().catch(() => null)) ?? {}
        // `ban`: the player of that report sends nothing more, and reads `say`, or their launcher's own words; `lift`: they may again.
        if (ban !== undefined) {
          if (!Number.isSafeInteger(ban) || ban < 1 || typeof say !== 'string' || say.length > MAX_BANNED) return answer(400)
          return env.COUNTS.get(env.COUNTS.idFromName('all')).fetch('https://counts/ban', { method: 'POST', body: JSON.stringify({ number: ban, say: say.trim(), lift: lift === true }) })
        }
        if (typeof done !== 'string' || done.length > 160 || typeof say !== 'string' || say.length > MAX_ANSWER || !(state === undefined || Object.hasOwn(STATES, state))) return answer(400)
        // What is fixed is so in a version, and the player is told in which.
        if ((state === 'Fixed') !== (typeof version === 'string' && VERSION.test(version))) return answer(400)
        // `copy`: into the channel the players read, for a bug from before it was there; nothing else is done to it.
        const body = JSON.stringify({ bug: done, say: say.trim(), ...(state && { state }), ...(version && { version }), ...(copy === true && { copy }) })
        return env.COUNTS.get(env.COUNTS.idFromName('all')).fetch('https://counts/done', { method: 'POST', body })
      }
      if (request.method !== 'GET') return answer(405)
      if (url.pathname === COUNTED) return env.COUNTS.get(env.COUNTS.idFromName('all')).fetch('https://counts/counted')
      const since = Number(url.searchParams.get('since') ?? 0)
      if (!Number.isSafeInteger(since) || since < 0) return answer(400)
      return env.COUNTS.get(env.COUNTS.idFromName('all')).fetch(`https://counts/read?since=${since}`)
    }
    if (url.pathname === NOW) {
      if (request.method !== 'GET') return answer(405)
      // Open to all, so not asked of the object at each call.
      if (Date.now() - now.at >= NOW_KEPT_MS) {
        const said = await env.COUNTS.get(env.COUNTS.idFromName('all')).fetch('https://counts/now')
        if (!said.ok) return answer(503)
        now = { at: Date.now(), body: await said.json() }
      }
      return answer(200, now.body)
    }
    if (url.pathname === FOLLOWED) {
      if (request.method !== 'GET') return answer(405)
      const asked = url.searchParams.get('n') ?? ''
      if (!NUMBERS.test(asked)) return answer(400)
      return env.COUNTS.get(env.COUNTS.idFromName('all')).fetch(`https://counts/followed?n=${asked}`)
    }
    const sent = SENT[url.pathname]
    if (!sent) return answer(404)
    if (request.method !== 'POST') return answer(405)
    const text = await textOf(request, sent.most)
    if (text === null) return answer(413)
    const read = sent.read(text)
    if (!read) return answer(400)
    const counts = env.COUNTS.get(env.COUNTS.idFromName('all'))
    return counts.fetch(sent.to, {
      method: 'POST',
      body: JSON.stringify({ ...read, from: householdOf(request.headers.get('cf-connecting-ip') ?? '') }),
    })
  },
}

/** The body, or null past `most` bytes: read no further than that, whatever length it says it has, or does not say. */
async function textOf(request, most) {
  if (Number(request.headers.get('content-length') ?? 0) > most) return null
  if (!request.body) return ''
  const reader = request.body.getReader()
  const parts = []
  let size = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    size += value.byteLength
    if (size > most) {
      await reader.cancel().catch(() => {})
      return null
    }
    parts.push(value)
  }
  const all = new Uint8Array(size)
  parts.reduce((at, part) => (all.set(part, at), at + part.byteLength), 0)
  return new TextDecoder().decode(all)
}

/** Whether the request carries `key`, compared through hashes so that the time taken says nothing of it. */
async function holdsKey(request, key) {
  if (typeof key !== 'string' || key.length < 32) return false
  const hash = async text => new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)))
  const [given, wanted] = await Promise.all([hash(request.headers.get('authorization') ?? ''), hash(`Bearer ${key}`)])
  return given.reduce((other, byte, i) => other | (byte ^ wanted[i]), 0) === 0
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
    this.sql.exec('CREATE TABLE IF NOT EXISTS slots (slot INTEGER PRIMARY KEY, plays INTEGER NOT NULL)')
    // A game told of for longer than one window: one more from its slot on, one less from the slot where that ends. The slots
    // gone by are folded into `turned` (`kept`).
    this.sql.exec('CREATE TABLE IF NOT EXISTS turns (slot INTEGER PRIMARY KEY, more INTEGER NOT NULL)')
    // Counted by minutes before: those of the last ones go on in the middle of theirs.
    this.sql.exec('CREATE TABLE IF NOT EXISTS minutes (minute INTEGER PRIMARY KEY, plays INTEGER NOT NULL)')
    this.sql.exec('INSERT OR IGNORE INTO slots SELECT minute * 6 + 3, plays FROM minutes')
    this.sql.exec('DELETE FROM minutes')
    this.sql.exec(
      'CREATE TABLE IF NOT EXISTS days (day TEXT, version TEXT, players INTEGER NOT NULL, PRIMARY KEY (day, version)) WITHOUT ROWID',
    )
    // One row a day, never deleted: their sum is the total.
    this.sql.exec(
      'CREATE TABLE IF NOT EXISTS refusals (day TEXT PRIMARY KEY, refused INTEGER NOT NULL, back INTEGER NOT NULL) WITHOUT ROWID',
    )
    this.sql.exec('CREATE TABLE IF NOT EXISTS kept (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID')
    this.reports = new Reports(
      this.sql,
      env,
      () => this.now(),
      (url, init) => this.send(url, init),
    )
    this.watch = new Watch(
      key => this.kept(key),
      (key, value) => this.keep(key, value),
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

  /** The players of the days before `day`, the oldest first. They change no more: they are added up once, not at every look. */
  daysBefore(day) {
    if (this.gone?.day !== day) {
      const days = this.sql.exec('SELECT day, SUM(players) AS n FROM days WHERE day < ? GROUP BY day ORDER BY day DESC LIMIT ?', day, SHOWN_DAYS).toArray()
      this.gone = { day, days: days.map(d => [d.day, d.n]).reverse() }
    }
    return this.gone.days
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
    const url = new URL(request.url)
    if (url.pathname === '/watch') {
      // No address stays longer than was said, though nobody sends any more.
      if (this.now() - this.senders.since >= EVERY * 60_000) this.senders = { since: 0, all: 0, by: new Map() }
      this.reports.forget(this.now())
      await this.watch.look()
      return answer(200)
    }
    if (url.pathname === '/now') {
      const { playing, versions } = this.numbers(this.now())
      const since = this.everyoneSince(dayOf(this.now(), this.zone))
      const today = versions.reduce((sum, v) => sum + v.players, 0)
      const day = dayOf(this.now(), this.zone)
      const days = [...this.daysBefore(day), ...(versions.length ? [[day, today]] : [])].slice(-SHOWN_DAYS)
      return answer(200, { playing, today, everyone: Number(this.kept('everyone')), since, days })
    }
    if (url.pathname === '/counted') {
      const at = this.now()
      const sent = [...this.senders.by.values()]
      return answer(200, {
        ...this.numbers(at),
        refusals: this.refusals(),
        // Since this window began (ten minutes at most, or less after a start): who sent, games and refusals, as numbers.
        window: { seconds: Math.round((at - this.senders.since) / 1000), plays: this.senders.all, senders: sent.length, most: Math.max(0, ...sent) },
        minutes: this.sql.exec('SELECT slot / 6 AS minute, SUM(plays) AS n FROM slots GROUP BY slot / 6 ORDER BY minute').toArray().map(m => m.n),
        looked: JSON.parse(this.kept('looked') ?? 'null'),
        // The last name each channel took: one that stays behind is a channel the bot may no longer rename.
        shown: Object.fromEntries(this.sql.exec("SELECT key, value FROM kept WHERE key LIKE 'name %'").toArray().map(k => [k.key.slice(5), k.value])),
      })
    }
    if (url.pathname === '/followed') return answer(200, { reports: this.reports.followed(url.searchParams.get('n').split(',').map(Number)) })
    if (url.pathname === '/ban') {
      const { number, say, lift } = await request.json()
      return answer(this.reports.ban(number, say, lift).status)
    }
    if (url.pathname === '/done') {
      try {
        const { bug, say, state, version, copy } = await request.json()
        return answer((await (copy ? this.reports.copy(bug) : this.reports.done(bug, say, state, version))).status)
      } catch (error) {
        console.error(`done: ${error?.name ?? 'error'}`)
        return answer(503)
      }
    }
    if (url.pathname === '/read') {
      try {
        const { status, body } = await this.reports.read(Number(url.searchParams.get('since')))
        return answer(status, body)
      } catch (error) {
        console.error(`read: ${error?.name ?? 'error'}`)
        return answer(503)
      }
    }
    if (url.pathname === '/report') {
      const { from, ...report } = await request.json()
      try {
        const { status, number, key, said } = await this.reports.take(report, from)
        return answer(status, status === 403 ? { said } : number && { number, key })
      } catch (error) {
        console.error(`report: ${error?.name ?? 'error'}`)
        return answer(503)
      }
    }
    if (url.pathname === '/back') {
      const { from, ...words } = await request.json()
      try {
        const { status, said } = await this.reports.back(words, from)
        return answer(status, status === 403 ? { said } : undefined)
      } catch (error) {
        console.error(`back: ${error?.name ?? 'error'}`)
        return answer(503)
      }
    }
    if (url.pathname === '/stop') {
      const { stop, minutes, from } = await request.json()
      const at = this.now()
      if (!this.allowed(from, at)) return answer(429)
      this.turn(Math.floor(at / SLOT_MS), endOf(at - stop * 1000, minutes), -1)
      return answer(200, { counted: true })
    }
    if (url.pathname === '/refused') {
      const { refused, from } = await request.json()
      const at = this.now()
      if (!this.allowed(from, at)) return answer(429)
      this.sql.exec(
        'INSERT INTO refusals VALUES (?, ?, ?) ON CONFLICT (day) DO UPDATE SET refused = refused + excluded.refused, back = back + excluded.back',
        dayOf(at, this.zone),
        refused ? 1 : 0,
        refused ? 0 : 1,
      )
      return answer(200, { counted: true })
    }
    const { version, last, minutes = EVERY, from } = await request.json()
    const at = this.now()
    if (!this.allowed(from, at)) return answer(429)
    const day = dayOf(at, this.zone)
    const slot = Math.floor(at / SLOT_MS)
    if (minutes > EVERY) this.turn(slot, endOf(at, minutes), 1)
    else this.sql.exec('INSERT INTO slots VALUES (?, 1) ON CONFLICT (slot) DO UPDATE SET plays = plays + 1', slot)
    const since = this.everyoneSince(day)
    // Never counted before, or only on a day before this total began: each launcher once, and nothing says which.
    if (last === null || last < since) this.keep('everyone', Number(this.kept('everyone')) + 1)
    if (last !== day) this.countPlayer(day, version)
    if ((await this.storage.getAlarm()) === null) await this.storage.setAlarm(at + FIRST_REFRESH_MS)
    return answer(200, { day, every: NEXT })
  }

  /** So many more from `slot` on, until `end`. */
  turn(slot, end, more) {
    if (end <= slot) return
    for (const [at, by] of [[slot, more], [end, -more]]) {
      this.sql.exec('INSERT INTO turns VALUES (?, ?) ON CONFLICT (slot) DO UPDATE SET more = more + excluded.more', at, by)
    }
  }

  /** The games told of for longer than one window, at `slot`. Made-up stops take nobody else below none. */
  turned(slot) {
    const since = this.sql.exec('SELECT SUM(more) AS n FROM turns WHERE slot <= ?', slot).toArray()[0].n ?? 0
    return Number(this.kept('turned') ?? 0) + since
  }

  /** The first day of the total of all players. It begins with that day's players, each of them counted once already. */
  everyoneSince(day) {
    const since = this.kept('everyone since')
    if (since) return since
    const { n } = this.sql.exec('SELECT SUM(players) AS n FROM days WHERE day = ?', day).toArray()[0]
    this.keep('everyone', n ?? 0)
    this.keep('everyone since', day)
    return day
  }

  countPlayer(day, version) {
    const known = this.sql.exec('SELECT version FROM days WHERE day = ?', day).toArray()
    // Made-up versions do not fill the table: past the most, players are counted under one name for all the rest.
    if (known.length >= MAX_VERSIONS && !known.some(k => k.version === version)) version = REST
    this.sql.exec(
      'INSERT INTO days VALUES (?, ?, 1) ON CONFLICT (day, version) DO UPDATE SET players = players + 1',
      day,
      version,
    )
  }

  /** Who refused to be counted and who came back: in all, and `[day, refused, back]` for each of the last days with any. */
  refusals() {
    const all = this.sql.exec('SELECT SUM(refused) AS refused, SUM(back) AS back FROM refusals').toArray()[0]
    const days = this.sql.exec('SELECT day, refused, back FROM refusals ORDER BY day DESC LIMIT ?', SHOWN_DAYS).toArray()
    return { refused: all.refused ?? 0, back: all.back ?? 0, days: days.map(d => [d.day, d.refused, d.back]).reverse() }
  }

  numbers(at) {
    const slot = Math.floor(at / SLOT_MS)
    const sent = this.sql.exec('SELECT SUM(plays) AS n FROM slots WHERE slot > ?', slot - SLOTS).toArray()[0].n ?? 0
    return {
      playing: sent + Math.max(0, this.turned(slot)),
      versions: this.sql
        .exec('SELECT version, players FROM days WHERE day = ? ORDER BY players DESC, version DESC', dayOf(at, this.zone))
        .toArray(),
    }
  }

  async alarm() {
    const at = this.now()
    this.everyoneSince(dayOf(at, this.zone))
    const numbers = { ...this.numbers(at), everyone: Number(this.kept('everyone')) }
    this.sql.exec('DELETE FROM slots WHERE slot <= ?', Math.floor(at / SLOT_MS) - SLOTS)
    const slot = Math.floor(at / SLOT_MS)
    this.keep('turned', Math.max(0, this.turned(slot)))
    this.sql.exec('DELETE FROM turns WHERE slot <= ?', slot)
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
    const each = Object.entries(wanted).flatMap(([what, name]) => channels(this.env[`CHANNEL_${what}`]).map(channel => [what, name, channel]))
    for (const [what, name, channel] of each) {
      if (this.kept(`name ${channel}`) === name) continue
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

/** The slot from which a message sent at `at` holds no more: a few seconds past its minutes, as the next one is late at most. */
const endOf = (at, minutes) => Math.floor((at + minutes * 60_000) / SLOT_MS) + 1

/** The channels a setting names: one, or several with commas between them, for the same counts on more than one server. */
export const channels = setting => (setting ?? '').split(',').map(id => id.trim()).filter(id => CHANNEL.test(id))

/** What a 429 asks for, in milliseconds. */
async function waitOf(response) {
  const { retry_after: seconds } = await response.json().catch(() => ({}))
  return Math.min(Number(seconds) || 60, 3600) * 1000
}

const number = n => new Intl.NumberFormat('en-US').format(n)

/** The name of each channel: `CHANNEL_PLAYING` and so on hold which one it is. */
export function names({ playing, versions, everyone }) {
  const today = versions.reduce((sum, v) => sum + v.players, 0)
  const said = { PLAYING: `Playing now: ${number(playing)}`, TODAY: `Players today: ${number(today)}` }
  if (everyone !== undefined) said.EVERYONE = `All players: ${number(everyone)}`
  // (Nobody yet today: yesterday's versions stay.)
  if (today > 0) {
    const [first] = versions
    const share = Math.round((100 * first.players) / today)
    said.VERSION = `${first.version}: ${share}%`
    said.OTHERS = `Other versions: ${100 - share}%`
  }
  return said
}
