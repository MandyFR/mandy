// Bug reports: what a player chose to send from the launcher, put in one Discord channel. One message a bug, with how
// many people sent it, and each report in that message's thread.
//
// Everything in a report was written on somebody's PC, so nothing of it is trusted: plain text alone, bounded, shown in
// code blocks or a .txt file, mentioning nobody.

const DISCORD = 'https://discord.com/api/v10/channels/'
export const MAX_REPORT = 200_000
const MAX_LOG = 150_000
/** Reports one address may send in an hour, and all of them in a day. */
const PER_ADDRESS = 4
const PER_DAY = 400
const HOUR = 3_600_000

const VERSION = /^\d{1,2}\.\d{1,2}\.\d{1,3}$/
const KEY = /^[a-z0-9][a-z0-9_.:+-]{2,79}$/
const CHANNEL = /^\d{17,20}$/

/** `text` on one line or more, without control characters, a way out of a code block or more than `most` characters. */
function plain(text, most, lines = false) {
  if (typeof text !== 'string') return ''
  const kept = text
    .replace(/\r\n?/g, '\n')
    // eslint-disable-next-line no-control-regex
    .replace(lines ? /[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/g : /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/g, ' ')
    .replaceAll('`', "'")
    .trim()
  return kept.length > most ? `${kept.slice(0, most - 1)}…` : kept
}

/** What the launcher sent, or null: `v`, `bug` (what tells one bug from another), `title`, `pc`, and what the player may add. */
export function readReport(text) {
  if (text.length > MAX_REPORT) return null
  let report
  try {
    report = JSON.parse(text)
  } catch {
    return null
  }
  if (typeof report !== 'object' || report === null) return null
  const { v, bug } = report
  if (typeof v !== 'string' || !VERSION.test(v) || typeof bug !== 'string' || !KEY.test(bug)) return null
  const title = plain(report.title, 90)
  if (!title) return null
  // The end of a log says more than its beginning.
  const log = typeof report.log === 'string' ? report.log.slice(-MAX_LOG) : ''
  return {
    version: v,
    bug,
    title,
    pc: plain(report.pc, 800, true),
    said: plain(report.said, 900, true),
    reply: plain(report.reply, 40),
    log: log.replace(/\u0000/g, ''),
  }
}

/** Keeps the bugs seen and writes them to Discord, inside the object that holds the counts. */
export class Reports {
  constructor(sql, env, clock, send) {
    this.sql = sql
    this.env = env
    this.now = clock
    this.send = send
    // Each address's places in its rolling hour: held while queued, kept when delivered, dropped when refused.
    this.senders = new Map()
    // Queued places by the hour they were taken in. Only delivered reports are written to `sent`.
    this.pending = new Map()
    this.queue = Promise.resolve()
    sql.exec(
      'CREATE TABLE IF NOT EXISTS bugs (bug TEXT PRIMARY KEY, message TEXT NOT NULL, reports INTEGER NOT NULL, title TEXT NOT NULL, first TEXT NOT NULL, last TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID',
    )
    sql.exec('CREATE TABLE IF NOT EXISTS sent (hour INTEGER PRIMARY KEY, reports INTEGER NOT NULL)')
  }

  /** Whether `from` may send at `at`, counted at once. take() reserves a place so that it can give it back. */
  allowed(from, at) {
    const place = this.reserve(from, at)
    if (!place) return false
    this.commit(place)
    return true
  }

  /** Takes a place for `from` at `at`, or returns null. The place lasts an hour from `at`, unless delivered earlier. */
  reserve(from, at) {
    for (const [address, places] of this.senders) {
      const current = places.filter(place => at - place.at < HOUR)
      if (current.length > 0) this.senders.set(address, current)
      else this.senders.delete(address)
    }
    const hour = Math.floor(at / HOUR)
    const delivered = this.sql.exec('SELECT SUM(reports) AS n FROM sent WHERE hour > ?', hour - 24).toArray()[0].n ?? 0
    let queued = 0
    for (const [held, count] of this.pending) {
      if (held <= hour - 24) this.pending.delete(held)
      else queued += count
    }
    const places = this.senders.get(from) ?? []
    if (places.length >= PER_ADDRESS || delivered + queued >= PER_DAY) return null
    const place = { at, hour }
    places.push(place)
    this.senders.set(from, places)
    this.pending.set(hour, (this.pending.get(hour) ?? 0) + 1)
    return place
  }

  unqueue(hour) {
    const held = this.pending.get(hour)
    if (held > 1) this.pending.set(hour, held - 1)
    else this.pending.delete(hour)
  }

  /** Discord took the report: it now counts, in the hour bucket it was admitted in. */
  commit(place) {
    this.sql.exec('DELETE FROM sent WHERE hour < ?', place.hour - 48)
    this.sql.exec('INSERT INTO sent VALUES (?, 1) ON CONFLICT (hour) DO UPDATE SET reports = reports + 1', place.hour)
    this.unqueue(place.hour)
  }

  /** Discord did not take the report: give back its place in the address hour and in the queued daily total. */
  refund(from, place) {
    this.unqueue(place.hour)
    const places = this.senders.get(from)
    if (!places) return
    const left = places.filter(kept => kept !== place)
    if (left.length > 0) this.senders.set(from, left)
    else this.senders.delete(from)
  }

  /** One at a time, so that two first reports of a bug make one message. The status for the launcher, and its number. */
  take(report, from) {
    const place = this.reserve(from, this.now())
    if (!place) return Promise.resolve({ status: 429 })
    const done = this.queue.then(() => this.write(report)).then(
      result => {
        if (result?.status === 200) this.commit(place)
        else this.refund(from, place)
        return result
      },
      error => {
        this.refund(from, place)
        throw error
      },
    )
    this.queue = done.catch(() => {})
    return done
  }

  async write(report) {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const known = this.sql.exec('SELECT * FROM bugs WHERE bug = ?', report.bug).toArray()[0]
    const bug = {
      title: known?.title ?? report.title,
      reports: (known?.reports ?? 0) + 1,
      first: known?.first ?? report.version,
      last: report.version,
    }
    const at = Math.floor(this.now() / 1000)
    let message = known?.message
    if (message) {
      const edited = await this.discord(`${channel}/messages/${message}`, 'PATCH', headline(bug, at))
      if (edited.status === 404) message = undefined
      else if (edited.status === 429) return { status: 503 }
    }
    if (!message) {
      const posted = await this.discord(`${channel}/messages`, 'POST', headline(bug, at))
      if (!posted.ok) return { status: 503 }
      message = (await posted.json()).id
      const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', {
        name: bug.title,
        auto_archive_duration: 10080,
      })
      if (!thread.ok) return { status: 503 }
    }
    this.sql.exec(
      'INSERT INTO bugs VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (bug) DO UPDATE SET message = excluded.message, reports = excluded.reports, last = excluded.last, at = excluded.at',
      report.bug,
      message,
      bug.reports,
      bug.title,
      bug.first,
      bug.last,
      at,
    )
    const body = new FormData()
    body.set('payload_json', JSON.stringify(entry(report, bug.reports)))
    if (report.log) body.set('files[0]', new Blob([report.log], { type: 'text/plain' }), `report-${bug.reports}.txt`)
    const told = await this.discord(`${message}/messages`, 'POST', body)
    if (!told.ok) return { status: 503 }
    return { status: 200, number: bug.reports }
  }

  async discord(path, method, body) {
    const headers = { authorization: `Bot ${this.env.DISCORD_BOT_TOKEN}` }
    if (!(body instanceof FormData)) headers['content-type'] = 'application/json'
    const response = await this.send(DISCORD + path, {
      method,
      headers,
      body: body instanceof FormData ? body : JSON.stringify(body),
    })
    if (!response.ok) console.error(`discord: ${response.status} for a report`)
    return response
  }
}

const nobody = { parse: [] }

/** A bug's own message. */
export function headline(bug, at) {
  const versions = bug.first === bug.last ? bug.first : `${bug.first} to ${bug.last}`
  const reports = bug.reports === 1 ? '1 report' : `${bug.reports} reports`
  return { content: `\`${bug.title}\`\n**${reports}** · ${versions} · last <t:${at}:R>`, allowed_mentions: nobody }
}

/** One report, in its bug's thread. */
export function entry(report, number) {
  const parts = [`**#${number}** · ${report.version}${report.reply ? ` · answer to \`${report.reply}\`` : ''}`]
  if (report.said) parts.push(`\`\`\`\n${report.said}\n\`\`\``)
  if (report.pc) parts.push(`\`\`\`\n${report.pc}\n\`\`\``)
  return { content: parts.join('\n'), allowed_mentions: nobody }
}
