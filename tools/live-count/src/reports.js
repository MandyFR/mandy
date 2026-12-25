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
/** And how often it may try, sent or not: Discord away is no reason to be flooded. */
const TRIES = 12
const PER_DAY = 400
const HOUR = 3_600_000
/** What one reading gives: this many bugs, and the last reports of each. */
const READ_BUGS = 6
const READ_REPORTS = 5
/** What the launcher names a report the player wrote without a crash: each is something else, so each is a bug of its own. */
const BY_HAND = 'manual'
/** Where Discord keeps a message's file: nothing else is fetched. */
const FILE = /^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\//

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
    this.senders = { since: 0, by: new Map() }
    this.queue = Promise.resolve()
    sql.exec(
      'CREATE TABLE IF NOT EXISTS bugs (bug TEXT PRIMARY KEY, message TEXT NOT NULL, reports INTEGER NOT NULL, title TEXT NOT NULL, first TEXT NOT NULL, last TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID',
    )
    sql.exec('CREATE TABLE IF NOT EXISTS sent (hour INTEGER PRIMARY KEY, reports INTEGER NOT NULL)')
  }

  /** Whether `from` may send now: few enough of their reports went in this hour, and not too many tries. */
  allowed(from, at) {
    if (at - this.senders.since >= HOUR) this.senders = { since: at, by: new Map() }
    const sender = this.senders.by.get(from) ?? { sent: 0, tries: 0 }
    this.senders.by.set(from, sender)
    sender.tries += 1
    return sender.sent < PER_ADDRESS && sender.tries <= TRIES
  }

  /** One at a time, so that two first reports of a bug make one message. The status for the launcher, and its number. */
  take(report, from) {
    if (!this.allowed(from, this.now())) return Promise.resolve({ status: 429 })
    const done = this.queue.then(async () => {
      const hour = Math.floor(this.now() / HOUR)
      const today = this.sql.exec('SELECT SUM(reports) AS n FROM sent WHERE hour > ?', hour - 24).toArray()[0].n ?? 0
      const sender = this.senders.by.get(from)
      // (Asked again: others of theirs may have gone in while this one waited.)
      if (today >= PER_DAY || sender?.sent >= PER_ADDRESS) return { status: 429 }
      const result = await this.write(report)
      // Only a report Discord took counts: while it is away, nobody loses their turn, nor the day its room.
      if (result.status === 200) {
        if (sender) sender.sent += 1
        this.sql.exec('INSERT INTO sent VALUES (?, 1) ON CONFLICT (hour) DO UPDATE SET reports = reports + 1', hour)
        this.sql.exec('DELETE FROM sent WHERE hour < ?', hour - 48)
      }
      return result
    })
    this.queue = done.catch(() => {})
    return done
  }

  async write(report) {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    if (report.bug === BY_HAND) return this.writeByHand(report, channel)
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
    const told = await this.tell(message, report, bug.reports)
    if (!told.ok) return { status: 503 }
    // Reported again: it is to be looked into again. (The report is in: a mark that stays is no failure.)
    if (known?.message === message) await this.discord(`${channel}/messages/${message}/${DONE}`, 'DELETE').catch(() => {})
    return { status: 200, number: bug.reports }
  }

  /** A report with no crash: a message of its own, named by what the player wrote. They used to share one message, where
   *  nobody saw the next ones come. */
  async writeByHand(report, channel) {
    const { n, old } = this.sql
      .exec(
        `SELECT COUNT(CASE WHEN bug GLOB '${BY_HAND}-[0-9]*' THEN 1 END) AS n, MAX(CASE WHEN bug = '${BY_HAND}' THEN reports ELSE 0 END) AS old FROM bugs`,
      )
      .toArray()[0]
    const number = n + (old ?? 0) + 1
    const about = plain(report.said, 60)
    const title = about ? `Report ${number}: ${about}` : `Report ${number}, nothing written`
    const at = Math.floor(this.now() / 1000)
    const bug = { title, reports: 1, first: report.version, last: report.version }
    const posted = await this.discord(`${channel}/messages`, 'POST', headline(bug, at))
    if (!posted.ok) return { status: 503 }
    const message = (await posted.json()).id
    const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', { name: title, auto_archive_duration: 10080 })
    if (!thread.ok) return { status: 503 }
    const told = await this.tell(message, report, number)
    if (!told.ok) return { status: 503 }
    this.sql.exec('INSERT INTO bugs VALUES (?, ?, 1, ?, ?, ?, ?)', `${BY_HAND}-${number}`, message, title, bug.first, bug.last, at)
    return { status: 200, number }
  }

  /** One report, in the thread of `message`, with its log as a file. */
  tell(message, report, number) {
    const body = new FormData()
    body.set('payload_json', JSON.stringify(entry(report, number)))
    if (report.log) body.set('files[0]', new Blob([report.log], { type: 'text/plain' }), `report-${number}.txt`)
    return this.discord(`${message}/messages`, 'POST', body)
  }

  /** The reports sent after `since` (in seconds), the newest bugs first, read back from Discord: nothing more is kept here. */
  async read(since) {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const bugs = this.sql.exec('SELECT * FROM bugs WHERE at > ? ORDER BY at DESC', since).toArray()
    const said = []
    for (const { bug, message, title, reports, first, last, at } of bugs.slice(0, READ_BUGS)) {
      const answered = await this.discord(`${message}/messages?limit=${READ_REPORTS}`, 'GET')
      if (!answered.ok) return { status: 503 }
      const entries = []
      for (const post of await answered.json()) {
        const sent = Math.floor(Date.parse(post.timestamp) / 1000)
        if (!(sent > since)) continue
        const [file] = post.attachments ?? []
        let log = ''
        if (file && FILE.test(file.url)) {
          const got = await this.send(file.url, { method: 'GET', headers: {} })
          if (got.ok) log = (await got.text()).slice(-MAX_LOG)
        }
        entries.push({ sent, text: post.content, log })
      }
      said.push({ bug, title, reports, first, last, at, entries })
    }
    return { status: 200, body: { bugs: said, more: Math.max(0, bugs.length - READ_BUGS) } }
  }

  /** Marks a bug as looked into. */
  async done(bug) {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const known = this.sql.exec('SELECT message FROM bugs WHERE bug = ?', bug).toArray()[0]
    if (!known) return { status: 404 }
    const marked = await this.discord(`${channel}/messages/${known.message}/${DONE}`, 'PUT')
    return { status: marked.ok ? 200 : 503 }
  }

  async discord(path, method, body) {
    const headers = { authorization: `Bot ${this.env.DISCORD_BOT_TOKEN}` }
    if (!(body instanceof FormData)) headers['content-type'] = 'application/json'
    const response = await this.send(DISCORD + path, {
      method,
      headers,
      body: body === undefined || body instanceof FormData ? body : JSON.stringify(body),
    })
    if (!response.ok) console.error(`discord: ${response.status} for a report`)
    return response
  }
}

const nobody = { parse: [] }
/** On a bug's message once somebody looked into it; gone when it is reported again. */
const DONE = `reactions/${encodeURIComponent('✅')}/@me`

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
