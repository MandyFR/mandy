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
/** All addresses together in an hour, sent or not: one person can have as many addresses as they like. */
const TRIES_ALL = 300
/** Reports that wait for their turn, at most. */
const WAITING = 20
/** How long Discord has to answer one request: without an end, one that never came held all the others. */
const PATIENCE_MS = 10_000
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
  // (Cut between two characters, never through one: Discord may refuse half of an emoji.)
  return (kept.length > most ? `${kept.slice(0, most - 1).replace(/[\ud800-\udbff]$/, '')}…` : kept).toWellFormed()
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
  // The names given here to reports written by hand are nobody else's to send.
  if (bug.startsWith(`${BY_HAND}-`)) return null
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
    this.senders = { since: 0, tries: 0, by: new Map() }
    this.queue = Promise.resolve()
    this.waiting = 0
    sql.exec(
      'CREATE TABLE IF NOT EXISTS bugs (bug TEXT PRIMARY KEY, message TEXT NOT NULL, reports INTEGER NOT NULL, title TEXT NOT NULL, first TEXT NOT NULL, last TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID',
    )
    sql.exec('CREATE TABLE IF NOT EXISTS sent (hour INTEGER PRIMARY KEY, reports INTEGER NOT NULL)')
    // Each bug's message in the channel every player reads (`show`).
    sql.exec('CREATE TABLE IF NOT EXISTS copies (bug TEXT PRIMARY KEY, message TEXT NOT NULL) WITHOUT ROWID')
    // The number of the last report written by hand: kept by itself, so that it only goes up. It begins above those there are.
    sql.exec('CREATE TABLE IF NOT EXISTS numbers (name TEXT PRIMARY KEY, last INTEGER NOT NULL) WITHOUT ROWID')
    sql.exec(
      `INSERT OR IGNORE INTO numbers SELECT '${BY_HAND}', MAX(COALESCE(MAX(CASE WHEN bug = '${BY_HAND}' THEN reports END), 0), COALESCE(MAX(CASE WHEN bug GLOB '${BY_HAND}-[0-9]*' THEN CAST(SUBSTR(bug, ${BY_HAND.length + 2}) AS INTEGER) END), 0)) FROM bugs`,
    )
  }

  /** Whether `from` may send now: few enough of their reports went in this hour, and not too many tries. */
  allowed(from, at) {
    this.forget(at)
    if (this.senders.since === 0) this.senders.since = at
    const sender = this.senders.by.get(from) ?? { sent: 0, tries: 0 }
    // Refused by its own limits, an address takes nothing of what all have together: it could shut the door on them.
    if (sender.sent >= PER_ADDRESS || sender.tries >= TRIES || this.senders.tries >= TRIES_ALL) return false
    this.senders.by.set(from, sender)
    sender.tries += 1
    this.senders.tries += 1
    return true
  }

  /** The addresses go after an hour, whether or not somebody sends then (asked for every two minutes). */
  forget(at) {
    if (this.senders.since > 0 && at - this.senders.since >= HOUR) this.senders = { since: 0, tries: 0, by: new Map() }
  }

  /** One at a time, so that two first reports of a bug make one message. The status for the launcher, and its number. */
  take(report, from) {
    if (!this.allowed(from, this.now())) return Promise.resolve({ status: 429 })
    // Each waits with its log in memory: while Discord is slow, few enough do.
    if (this.waiting >= WAITING) return Promise.resolve({ status: 503 })
    this.waiting += 1
    const done = this.queue.then(() => {
      const hour = Math.floor(this.now() / HOUR)
      const today = this.sql.exec('SELECT SUM(reports) AS n FROM sent WHERE hour > ?', hour - 24).toArray()[0].n ?? 0
      const sender = this.senders.by.get(from)
      // (Asked again: others of theirs may have gone in while this one waited.)
      if (today >= PER_DAY || sender?.sent >= PER_ADDRESS) return { status: 429 }
      // It counts once something of it is in the channel, whatever becomes of the rest. Discord away counts for nobody.
      let counted = false
      return this.write(report, () => {
        if (counted) return
        counted = true
        if (sender) sender.sent += 1
        this.sql.exec('INSERT INTO sent VALUES (?, 1) ON CONFLICT (hour) DO UPDATE SET reports = reports + 1', hour)
        this.sql.exec('DELETE FROM sent WHERE hour < ?', hour - 48)
      })
    }).finally(() => (this.waiting -= 1))
    this.queue = done.catch(() => {})
    // (No answer in time is Discord away, like a refusal.)
    return done.catch(error => {
      if (error?.name === 'TimeoutError') return { status: 503 }
      throw error
    })
  }

  async write(report, shown) {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    if (report.bug === BY_HAND) return this.writeByHand(report, channel, shown)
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
      else if (edited.ok) shown()
    }
    if (!message) {
      const posted = await this.discord(`${channel}/messages`, 'POST', headline(bug, at))
      if (!posted.ok) return { status: 503 }
      shown()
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
    if (told.ok) shown()
    if (!told.ok) return { status: 503 }
    await this.show(report.bug, bug, at, report, bug.reports)
    // Reported again: it is to be looked into again. (The report is in: a mark that stays is no failure.)
    if (known?.message === message) await this.discord(`${channel}/messages/${message}/${DONE}`, 'DELETE').catch(() => {})
    return { status: 200, number: bug.reports }
  }

  /** A report with no crash: a message of its own, named by what the player wrote. They used to share one message, where
   *  nobody saw the next ones come. */
  async writeByHand(report, channel, shown) {
    const number = this.sql.exec('SELECT last FROM numbers WHERE name = ?', BY_HAND).toArray()[0].last + 1
    const about = plain(report.said, 60)
    const title = about ? `Report ${number}: ${about}` : `Report ${number}, nothing written`
    const at = Math.floor(this.now() / 1000)
    const bug = { title, reports: 1, first: report.version, last: report.version }
    const posted = await this.discord(`${channel}/messages`, 'POST', headline(bug, at))
    if (!posted.ok) return { status: 503 }
    // The number is on the screen: it is used, and the message known, whatever becomes of the rest.
    shown()
    this.sql.exec('UPDATE numbers SET last = ? WHERE name = ?', number, BY_HAND)
    const message = (await posted.json()).id
    this.sql.exec('INSERT OR REPLACE INTO bugs VALUES (?, ?, 1, ?, ?, ?, ?)', `${BY_HAND}-${number}`, message, title, bug.first, bug.last, at)
    const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', { name: title, auto_archive_duration: 10080 })
    if (!thread.ok) return { status: 503 }
    const told = await this.tell(message, report, number)
    if (told.ok) await this.show(`${BY_HAND}-${number}`, bug, at, report, number)
    return told.ok ? { status: 200, number } : { status: 503 }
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
        if (!(sent > since) || post.content?.startsWith(ANSWER)) continue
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

  /** The same report in the channel every player reads (`CHANNEL_ANSWERS`): the bug's message and its thread, as in the
   *  team's. Never a failure of the report's: it is in the team's channel by now. */
  async show(key, bug, at, report, number) {
    const open = this.env.CHANNEL_ANSWERS ?? ''
    if (!CHANNEL.test(open)) return
    try {
      const before = this.copyOf(key)
      const edited = before && (await this.discord(`${open}/messages/${before}`, 'PATCH', headline(named(bug), at)))
      const message = before && edited.status !== 404 ? before : await this.open(open, key, bug, at)
      if (!message) return
      await this.tell(message, unnamed(report), number)
      if (message === before) await this.discord(`${open}/messages/${message}/${DONE}`, 'DELETE')
    } catch (error) {
      console.error(`shown: ${error?.name ?? 'error'}`)
    }
  }

  copyOf(key) {
    return this.sql.exec('SELECT message FROM copies WHERE bug = ?', key).toArray()[0]?.message
  }

  /** A bug's message for the players, with its thread; undefined where one of the two is refused. */
  async open(channel, key, bug, at) {
    const posted = await this.discord(`${channel}/messages`, 'POST', headline(named(bug), at))
    if (!posted.ok) return undefined
    const message = (await posted.json()).id
    const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', { name: named(bug).title, auto_archive_duration: 10080 })
    if (!thread.ok) {
      await this.discord(`${channel}/messages/${message}`, 'DELETE')
      return undefined
    }
    this.sql.exec('INSERT OR REPLACE INTO copies VALUES (?, ?)', key, message)
    return message
  }

  async answerInCopy(bug, say) {
    const message = this.copyOf(bug)
    if (!message) return
    try {
      if (say) await this.discord(`${message}/messages`, 'POST', { content: `${ANSWER}\n${say}`, allowed_mentions: nobody })
      await this.discord(`${this.env.CHANNEL_ANSWERS}/messages/${message}/${DONE}`, 'PUT')
    } catch (error) {
      console.error(`answer shown: ${error?.name ?? 'error'}`)
    }
  }

  /** A bug from before there was a channel for the players, copied there with all that is in its thread. */
  async copy(key) {
    const [team, open] = [this.env.CHANNEL_REPORTS ?? '', this.env.CHANNEL_ANSWERS ?? '']
    if (!CHANNEL.test(team) || !CHANNEL.test(open) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const bug = this.sql.exec('SELECT * FROM bugs WHERE bug = ?', key).toArray()[0]
    if (!bug) return { status: 404 }
    if (this.copyOf(key)) return { status: 200 }
    const thread = await this.discord(`${bug.message}/messages?limit=50`, 'GET')
    if (!thread.ok) return { status: 503 }
    const message = await this.open(open, key, bug, bug.at)
    if (!message) return { status: 503 }
    let answered = false
    for (const post of (await thread.json()).reverse()) {
      if (!post.content) continue
      answered = post.content.startsWith(ANSWER)
      const body = new FormData()
      body.set('payload_json', JSON.stringify({ content: withoutNames(post.content), allowed_mentions: nobody }))
      const [file] = post.attachments ?? []
      if (file && FILE.test(file.url)) {
        const got = await this.send(file.url, { method: 'GET', headers: {} })
        if (got.ok) body.set('files[0]', new Blob([withoutNames(await got.text())], { type: 'text/plain' }), file.filename)
      }
      const told = await this.discord(`${message}/messages`, 'POST', body)
      if (!told.ok) {
        // Not half of it: the next time begins anew.
        await this.discord(`${open}/messages/${message}`, 'DELETE')
        this.sql.exec('DELETE FROM copies WHERE bug = ?', key)
        return { status: 503 }
      }
    }
    if (answered) await this.discord(`${open}/messages/${message}/${DONE}`, 'PUT')
    return { status: 200 }
  }

  /** Marks a bug as looked into, with `say` in its thread first when there is something to say: a mark without the words
   *  that go with it would tell the player nothing. */
  async done(bug, say = '') {
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const known = this.sql.exec('SELECT message, title FROM bugs WHERE bug = ?', bug).toArray()[0]
    if (!known) return { status: 404 }
    if (say) {
      const said = await this.discord(`${known.message}/messages`, 'POST', { content: `${ANSWER}\n${say}`, allowed_mentions: nobody })
      if (!said.ok) return { status: said.status === 404 ? 404 : 503 }
    }
    const marked = await this.discord(`${channel}/messages/${known.message}/${DONE}`, 'PUT')
    await this.answerInCopy(bug, say)
    return { status: marked.ok ? 200 : 503 }
  }

  async discord(path, method, body) {
    const headers = { authorization: `Bot ${this.env.DISCORD_BOT_TOKEN}` }
    if (!(body instanceof FormData)) headers['content-type'] = 'application/json'
    const response = await this.send(DISCORD + path, {
      method,
      headers,
      body: body === undefined || body instanceof FormData ? body : JSON.stringify(body),
      signal: AbortSignal.timeout(PATIENCE_MS),
    })
    if (!response.ok) console.error(`discord: ${response.status} for a report`)
    return response
  }
}

const nobody = { parse: [] }
/** Words that are nobody's name, in a path or a log. */
const NOBODY = /^(?:admin|administrat(?:eu|o)r|all users|default(?: user)?|deck|desktop|game|gam(?:er|ing)|home|leonida|mandy|owner|player|public|steam|user|users|utilisateur|windows|<\w+>)$/i

/** `text` for the channel everybody reads. The launcher takes the names, the folders and the addresses out before a report
 *  leaves; whatever account's folder one still names has its name taken out here, wherever it stands. */
export function withoutNames(text) {
  const names = new Set()
  let out = text.replace(/((?:\b[a-z]:)?[\\/]+(?:users|home|documents and settings)[\\/]+)([^\\/\r\n"'`<>|:*?]{1,64})/gi, (whole, before, name) => {
    if (NOBODY.test(name.trim())) return whole
    names.add(name.trim())
    return `${before}<user>`
  })
  for (const name of names) {
    if (name.length < 3) continue
    const said = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    out = out.replace(new RegExp(`(?<![\\p{L}\\p{N}])${said}(?![\\p{L}\\p{N}])`, 'giu'), '<user>')
  }
  return out.replace(/[\w.+-]{1,64}@[\w-]{1,64}(?:\.[\w-]{1,64}){1,4}/g, '<address>')
}

const named = bug => ({ ...bug, title: withoutNames(bug.title).slice(0, 100) })
const unnamed = report => ({ ...report, said: withoutNames(report.said), pc: withoutNames(report.pc), log: withoutNames(report.log) })

/** How an answer of ours starts in a bug's thread: it is no report, and is not read back as one. */
export const ANSWER = '**From the team**'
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
