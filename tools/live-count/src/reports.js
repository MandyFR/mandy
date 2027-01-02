// Bug reports: what a player chose to send from the launcher, put in one Discord channel. One message a bug, with how
// many people sent it, and each report in that message's thread.
//
// Everything in a report was written on somebody's PC, so nothing of it is trusted: plain text alone, bounded, shown in
// code blocks or a .txt file, mentioning nobody.

const DISCORD = 'https://discord.com/api/v10/channels/'
export const MAX_REPORT = 200_000
const MAX_LOG = 150_000
const MAX_WORDS = 900
/** So many reports a launcher remembers, at most. */
const MINE = 20
/** So often a player adds to a report before we said something more. */
const BACKS = 5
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
const SECRET = /^[0-9a-f-]{36}$/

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
  try {
    const sent = JSON.parse(text)
    const report = reportOf(sent)
    // The numbers of those its launcher sent before: for `banned` alone, and kept nowhere.
    const mine = Array.isArray(sent?.mine) ? sent.mine.filter(number => Number.isSafeInteger(number) && number > 0).slice(0, MINE) : []
    return report && { ...report, ...(mine.length && { mine }) }
  } catch {
    return null
  }
}

function reportOf(report) {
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

/** What a player adds to a report they sent, or null: its `number`, the `key` its launcher got with it, how our last answer
 *  begins that the player read (`to`, empty before there is one), the words, and a new `report` with the log of their last
 *  game, if they send one: then there need be no words. */
export function readBack(text) {
  if (text.length > MAX_REPORT) return null
  let back
  try {
    back = JSON.parse(text)
  } catch {
    return null
  }
  const { number, key } = back ?? {}
  if (!Number.isSafeInteger(number) || number < 1 || typeof key !== 'string' || !SECRET.test(key) || typeof back.to !== 'string') return null
  const said = plain(back.said, MAX_WORDS, true)
  const report = back.report === undefined ? undefined : reportOf(back.report)
  if (report === null || (!said && !report)) return null
  return { number, key, to: begins(back.to), said, ...(report && { report }) }
}

/** What tells one answer from the next: how it begins, as the launcher shows it. */
const begins = answer => [...answer.replaceAll('\r\n', '\n').trim()].slice(0, 200).join('')

/** A bug by its name and its reports (`<bug>#<number>`), as a stretch of the names in order (`$` comes right after `#`): only those are read. */
const OF_BUG = 'bug = ? OR (bug >= ? AND bug < ?)'
const ofBug = key => [key, `${key}#`, `${key}$`]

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
    // Each report's post in the forum every player reads (`show`), by its bug and, for a crash, its number.
    sql.exec('CREATE TABLE IF NOT EXISTS posts (bug TEXT PRIMARY KEY, post TEXT NOT NULL) WITHOUT ROWID')
    // Where we are with each report, for the launcher it came from: it asks by the number.
    sql.exec('CREATE TABLE IF NOT EXISTS followed (bug TEXT PRIMARY KEY, number INTEGER NOT NULL, state TEXT NOT NULL, said TEXT NOT NULL, version TEXT NOT NULL DEFAULT \'\') WITHOUT ROWID')
    // Every launcher whose player sent a report asks by its number, and a row looked at counts even if it is not the one: the Free plan
    // has five million a day.
    sql.exec('CREATE INDEX IF NOT EXISTS followed_number ON followed (number)')
    sql.exec('CREATE INDEX IF NOT EXISTS bugs_at ON bugs (at)')
    // What tells the player of a report from others who know its number, and whether they wrote back to our last answer.
    sql.exec('CREATE TABLE IF NOT EXISTS talks (number INTEGER PRIMARY KEY, key TEXT NOT NULL, back INTEGER NOT NULL)')
    // The reports whose player may send no more, with our words to them, if there are any.
    sql.exec('CREATE TABLE IF NOT EXISTS bans (number INTEGER PRIMARY KEY, said TEXT NOT NULL)')
    // The number of the last report: kept by itself, so that it only goes up. It begins above those written by hand there are.
    sql.exec('CREATE TABLE IF NOT EXISTS numbers (name TEXT PRIMARY KEY, last INTEGER NOT NULL) WITHOUT ROWID')
    if (!sql.exec('SELECT last FROM numbers WHERE name = ?', BY_HAND).toArray().length) sql.exec(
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

  /** Our words to a player who may send no more, where one of these numbers is such a player's; else undefined. */
  banned(numbers) {
    if (!numbers.length) return undefined
    return this.sql.exec(`SELECT said FROM bans WHERE number IN (${numbers.map(() => '?').join()}) LIMIT 1`, ...numbers).toArray()[0]?.said
  }

  /** The player of report `number` may send nothing more, or may again. By the reports their launcher remembers: who they are is known
   *  nowhere here, so a launcher before 2.2.8, which does not say them, is not stopped, nor one that forgot them. */
  ban(number, said, lift) {
    if (!this.sql.exec('SELECT 1 FROM talks WHERE number = ?', number).toArray().length) return { status: 404 }
    if (lift) this.sql.exec('DELETE FROM bans WHERE number = ?', number)
    else this.sql.exec('INSERT OR REPLACE INTO bans VALUES (?, ?)', number, said)
    return { status: 200 }
  }

  /** One at a time, so that two first reports of a bug make one message. The status for the launcher, and its number. */
  take({ mine = [], ...report }, from) {
    if (!this.allowed(from, this.now())) return Promise.resolve({ status: 429 })
    const said = this.banned(mine)
    if (said !== undefined) return Promise.resolve({ status: 403, said })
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
    const number = this.nextNumber()
    const told = await this.tell(message, report, number)
    if (!told.ok) return { status: 503 }
    shown()
    const key = this.follow(`${report.bug}#${number}`, number)
    await this.show(`${report.bug}#${number}`, report.title, report)
    // Reported again: it is to be looked into again. (The report is in: a mark that stays is no failure.)
    if (known?.message === message) await this.discord(`${channel}/messages/${message}/${DONE}`, 'DELETE').catch(() => {})
    return { status: 200, number, key }
  }

  /** A report with no crash: a message of its own, named by what the player wrote. They used to share one message, where
   *  nobody saw the next ones come. */
  async writeByHand(report, channel, shown) {
    const number = this.lastNumber() + 1
    const about = plain(report.said, 60)
    const title = about ? `Report ${number}: ${about}` : `Report ${number}, nothing written`
    const at = Math.floor(this.now() / 1000)
    const bug = { title, reports: 1, first: report.version, last: report.version }
    const posted = await this.discord(`${channel}/messages`, 'POST', headline(bug, at))
    if (!posted.ok) return { status: 503 }
    // The number is on the screen: it is used, and the message known, whatever becomes of the rest.
    shown()
    this.nextNumber()
    const message = (await posted.json()).id
    this.sql.exec('INSERT OR REPLACE INTO bugs VALUES (?, ?, 1, ?, ?, ?, ?)', `${BY_HAND}-${number}`, message, title, bug.first, bug.last, at)
    const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', { name: title, auto_archive_duration: 10080 })
    if (!thread.ok) return { status: 503 }
    const told = await this.tell(message, report, number)
    if (!told.ok) return { status: 503 }
    const key = this.follow(`${BY_HAND}-${number}`, number)
    await this.show(`${BY_HAND}-${number}`, title, report)
    return { status: 200, number, key }
  }

  lastNumber() {
    return this.sql.exec('SELECT last FROM numbers WHERE name = ?', BY_HAND).toArray()[0].last
  }

  /** The number of a report, with a crash or without: no other has it, so its player finds it. */
  nextNumber() {
    const number = this.lastNumber() + 1
    this.sql.exec('UPDATE numbers SET last = ? WHERE name = ?', number, BY_HAND)
    return number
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

  /** The report in the forum every player reads (`CHANNEL_ANSWERS`), a post of its own: crashes of one name can be of
   *  different causes. Never a failure of the report's: it is in the team's channel by now. */
  async show(key, title, report) {
    const forum = this.env.CHANNEL_ANSWERS ?? ''
    if (!CHANNEL.test(forum)) return
    try {
      await this.post(forum, key, title, unnamed(report))
    } catch (error) {
      console.error(`shown: ${error?.name ?? 'error'}`)
    }
  }

  /** The posts of a bug, or the one of a report (`<bug>#<number>`). */
  postsOf(key) {
    return this.sql.exec(`SELECT bug, post FROM posts WHERE ${OF_BUG}`, ...ofBug(key)).toArray()
  }

  /** A report's post in the forum; undefined where Discord refuses. */
  async post(forum, key, title, report) {
    const body = new FormData()
    const message = { content: opening(key, title, report), allowed_mentions: nobody }
    body.set('payload_json', JSON.stringify({ name: topic(key, title, report.said), auto_archive_duration: 10080, applied_tags: await this.tags(forum, ['Looking into it']), message }))
    if (report.log) body.set('files[0]', new Blob([report.log], { type: 'text/plain' }), 'log.txt')
    const made = await this.discord(`${forum}/threads`, 'POST', body)
    if (!made.ok) return undefined
    const { id } = await made.json()
    this.sql.exec('INSERT OR REPLACE INTO posts VALUES (?, ?)', key, id)
    return id
  }

  /** The forum's tags of these names, for those it has. */
  async tags(forum, names) {
    const asked = await this.discord(forum, 'GET')
    if (!asked.ok) return []
    const there = (await asked.json()).available_tags ?? []
    return names.flatMap(name => there.filter(tag => tag.name === name).slice(0, 1)).map(tag => tag.id)
  }

  /** Where we are with a report, with our answer if there is one: for its launcher, and in its post, by the tag alone (a new
   *  title would write a line in the post each time). Of a bug, in all its reports that are not done with. */
  async moveOn(key, say, state, version = '') {
    this.sql.exec(
      `UPDATE followed SET state = ?, version = ?, said = CASE ? WHEN '' THEN said ELSE ? END WHERE bug = ? OR (bug >= ? AND bug < ? AND state NOT IN (${DONE_WITH.map(() => '?').join()}))`,
      state, version, say, say, ...ofBug(key), ...DONE_WITH,
    )
    // (A new answer can be written back to.)
    if (say) this.sql.exec(`UPDATE talks SET back = 0 WHERE number IN (SELECT number FROM followed WHERE said = ? AND (${OF_BUG}))`, say, ...ofBug(key))
    const forum = this.env.CHANNEL_ANSWERS
    try {
      const posts = this.postsOf(key)
      if (!posts.length) return
      const [now, over, states] = [await this.tags(forum, [state]), await this.tags(forum, DONE_WITH), await this.tags(forum, Object.keys(STATES))]
      for (const { bug, post } of posts) {
        const there = await this.discord(post, 'GET')
        if (!there.ok) continue
        const { applied_tags: tags = [] } = await there.json()
        if (bug !== key && tags.some(tag => over.includes(tag))) continue
        if (say) await this.discord(`${post}/messages`, 'POST', { content: `${ANSWER}\n${say}`, allowed_mentions: nobody })
        await this.discord(post, 'PATCH', { archived: false, applied_tags: [...now, ...tags.filter(tag => !states.includes(tag))] })
      }
    } catch (error) {
      console.error(`answer shown: ${error?.name ?? 'error'}`)
    }
  }

  /** From now on its launcher can ask where we are with it (`followed`), and with the key it gets here write back (`back`). */
  follow(bug, number) {
    const key = crypto.randomUUID()
    this.sql.exec("INSERT OR IGNORE INTO followed VALUES (?, ?, 'Looking into it', '', '')", bug, number)
    this.sql.exec('INSERT OR REPLACE INTO talks VALUES (?, ?, 0)', number, key)
    return key
  }

  /** What the player adds to a report of theirs, with the log of their last game if they send it: in the bug's thread and in
   *  the report's post, and we look into it again. Not where a newer answer came meanwhile, nor where it is fixed in a later
   *  version than the one they play. */
  back({ number, key, to, said, report }, from) {
    if (!this.allowed(from, this.now())) return Promise.resolve({ status: 429 })
    // (Each waits with its log in memory, as a new report does.)
    if (this.waiting >= WAITING) return Promise.resolve({ status: 503 })
    this.waiting += 1
    const done = this.queue.then(async () => {
      const talk = this.sql.exec('SELECT followed.bug, state, said, version, key, back FROM talks JOIN followed USING (number) WHERE number = ?', number).toArray()[0]
      if (!talk || talk.key !== key) return { status: 404 }
      const ours = this.banned([number])
      if (ours !== undefined) return { status: 403, said: ours }
      const fixed = talk.state === 'Fixed' && !(report && talk.version && !older(report.version, talk.version))
      if (fixed || begins(talk.said) !== to) return { status: 409 }
      if (talk.back >= BACKS) return { status: 429 }
      const [name] = talk.bug.split('#')
      const bug = this.sql.exec('SELECT message FROM bugs WHERE bug = ?', name).toArray()[0]
      const channel = this.env.CHANNEL_REPORTS ?? ''
      if (!bug || !CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
      const told = await this.discord(`${bug.message}/messages`, 'POST', wroteBack(number, said, report))
      if (!told.ok) return { status: 503 }
      this.sql.exec('UPDATE talks SET back = back + 1 WHERE number = ?', number)
      this.sql.exec('UPDATE bugs SET at = ? WHERE bug = ?', Math.floor(this.now() / 1000), name)
      await this.discord(`${channel}/messages/${bug.message}/${DONE}`, 'DELETE').catch(() => {})
      try {
        for (const { post } of this.postsOf(talk.bug)) await this.discord(`${post}/messages`, 'POST', wroteBack(number, withoutNames(said), report && unnamed(report)))
      } catch (error) {
        console.error(`written back: ${error?.name ?? 'error'}`)
      }
      // (One that is being corrected stays so.)
      if (talk.state !== 'In dev') await this.moveOn(talk.bug, '', 'Looking into it')
      return { status: 200 }
    }).finally(() => (this.waiting -= 1))
    this.queue = done.catch(() => {})
    return done.catch(error => {
      if (error?.name === 'TimeoutError') return { status: 503 }
      throw error
    })
  }

  /** Where we are with the reports of these numbers: as the forum says it, to anybody. */
  followed(numbers) {
    const rows = this.sql.exec(`SELECT number, state, said, version FROM followed WHERE number IN (${numbers.map(() => '?').join()}) ORDER BY number`, ...numbers).toArray()
    return rows.map(({ number, state, said, version }) => ({ number, state: STATES[state], ...(version && { version }), answer: said }))
  }

  /** A bug from before there was the forum: its reports are put there, with their logs and our answer. */
  async copy(key) {
    const [team, forum] = [this.env.CHANNEL_REPORTS ?? '', this.env.CHANNEL_ANSWERS ?? '']
    if (!CHANNEL.test(team) || !CHANNEL.test(forum) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const bug = this.sql.exec('SELECT * FROM bugs WHERE bug = ?', key).toArray()[0]
    if (!bug) return { status: 404 }
    if (this.postsOf(key).length) return { status: 200 }
    const thread = await this.discord(`${bug.message}/messages?limit=50`, 'GET')
    if (!thread.ok) return { status: 503 }
    let made = 0
    for (const { content, attachments } of (await thread.json()).reverse()) {
      if (!content || content.startsWith(PLAYER)) continue
      if (content.startsWith(ANSWER)) {
        await this.moveOn(key, content.slice(ANSWER.length).trim(), 'Answered')
        continue
      }
      made += 1
      const report = unnamed({ ...reportIn(content), log: await this.logOf(attachments) })
      // (A crash's reports were counted within it: those numbers are others' too.)
      if (!(await this.post(forum, byHand(key) ? key : `${key}#old-${made}`, bug.title, report))) return { status: 503 }
    }
    return { status: made ? 200 : 503 }
  }

  async logOf([file] = []) {
    if (!file || !FILE.test(file.url)) return ''
    const got = await this.send(file.url, { method: 'GET', headers: {} })
    return got.ok ? (await got.text()).slice(-MAX_LOG) : ''
  }

  /** Marks a bug as looked into, with `say` in its thread first when there is something to say: a mark without the words
   *  that go with it would tell the player nothing. */
  async done(bug, said = '', state = 'Answered', version = '') {
    // (In which version is what the player wants to know.)
    const say = said || (state === 'Fixed' ? `Fixed in ${version}.` : '')
    const channel = this.env.CHANNEL_REPORTS ?? ''
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN) return { status: 503 }
    const [name] = bug.split('#')
    const known = this.sql.exec('SELECT message FROM bugs WHERE bug = ?', name).toArray()[0]
    if (!known) return { status: 404 }
    if (say) {
      const said = await this.discord(`${known.message}/messages`, 'POST', { content: `${ANSWER}\n${say}`, allowed_mentions: nobody })
      if (!said.ok) return { status: said.status === 404 ? 404 : 503 }
    }
    const marked = await this.discord(`${channel}/messages/${known.message}/${DONE}`, 'PUT')
    await this.moveOn(bug, say, state, version)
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

/** What a report of the thread says, read back (`entry`). */
function reportIn(content) {
  const blocks = [...content.matchAll(/```\n([^`]*)\n```/g)].map(found => found[1])
  const pc = blocks.findLast(block => /^(?:System|GPU): /m.test(block)) ?? ''
  const [, version = '', reply = ''] = /^\*\*#\d+\*\* · ([\d.]+)(?: · answer to `([^`]*)`)?/.exec(content) ?? []
  return { version, reply, said: blocks.find(block => block !== pc) ?? '', pc }
}

/** Where we are with a report: the forum's tags, and what the launcher is told. `Looking into it`: the
 *  cause is searched; `In dev`: it is being corrected; `Fixed`: a correction was made, and the version it comes with is said; `Answered`: there was
 *  nothing to correct. */
export const STATES = { 'Looking into it': 'looking', 'In dev': 'dev', Fixed: 'fixed', Answered: 'answered' }
const DONE_WITH = ['Fixed', 'Answered']

/** Words somebody sent, as they are: a link is shown, not to be followed, and Discord makes nothing of the rest. */
const asIs = text => text.split(/(\b[a-z][a-z0-9+.-]*:\/\/\S+)/i).map((part, i) => (i % 2 ? `\`${part}\`` : part.replace(/[\\*_~|>#[\]()<:@-]/g, '\\$&'))).join('')

/** What happened, in words for a player: the launcher's own name of it is for us, and stands under it. */
const HAPPENED = [
  [/Graphics device lost/, 'The graphics card stopped responding'],
  [/Crash 0x/, 'The game crashed'],
  [/Panic in/, 'Mandy stopped on an error'],
  [/^/, 'The game stopped by itself'],
]

const byHand = key => key.startsWith(`${BY_HAND}-`)
/** The number a report's player was given, by the key of its post. */
const numberOf = key => new RegExp(`^(?:${BY_HAND}-|[^#]+#)(\\d+)$`).exec(key)?.[1]

/** The title of a report's post: its number and the player's own words, or what happened. */
export function topic(key, title, said) {
  const early = title.startsWith('Preparing shaders: ') ? ' while preparing the shaders' : ''
  const words = withoutNames(plain(said, 80)) || (byHand(key) ? 'Report' : `${HAPPENED.find(([form]) => form.test(title))[1]}${early}`)
  const number = numberOf(key)
  return plain(number ? `#${number} ${words}` : words, 95)
}

/** The first message of a report's post: the player's words, what from, then the PC, as they sent them. */
export function opening(key, title, { version, said, pc, reply }) {
  const facts = [`Mandy ${version}`, reply && `sent by ${asIs(reply)}`, !byHand(key) && asIs(plain(withoutNames(title), 90))].filter(Boolean).join(' · ')
  const written = words => [words || '*Nothing written.*', `-# ${facts}`, pc && `\`\`\`\n${pc}\n\`\`\``].filter(Boolean).join('\n')
  const message = written(asIs(said))
  return message.length <= 2000 ? message : written(`\`\`\`\n${said}\n\`\`\``).slice(0, 2000)
}

const unnamed = report => ({ ...report, said: withoutNames(report.said), pc: withoutNames(report.pc), log: withoutNames(report.log) })

/** How an answer of ours starts in a bug's thread: it is no report, and is not read back as one. */
export const ANSWER = '**From the team**'
/** How a player's words to our answer start: no report either. */
export const PLAYER = '**The player wrote back**'
function wroteBack(number, said, report) {
  const crash = report && report.bug !== BY_HAND ? ` · \`${report.title}\`` : ''
  const parts = [`${PLAYER} · #${number}${report ? ` · ${report.version}${crash}` : ''}`]
  for (const block of [said, report?.pc]) if (block) parts.push(`\`\`\`\n${block}\n\`\`\``)
  const message = { content: parts.join('\n'), allowed_mentions: nobody }
  if (!report?.log) return message
  const body = new FormData()
  body.set('payload_json', JSON.stringify(message))
  body.set('files[0]', new Blob([report.log], { type: 'text/plain' }), `report-${number}-more.txt`)
  return body
}

/** `2.2.6` is older than `2.2.10`. */
function older(version, than) {
  const [a, b] = [version, than].map(text => text.split('.').map(Number))
  const at = a.findIndex((part, i) => part !== b[i])
  return at >= 0 && a[at] < b[at]
}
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
