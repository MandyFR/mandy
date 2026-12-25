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

const FOLDER = '<folder>'
const ADDRESS = '<address>'

/** Replaces each match of `pattern` for which `instead` has a replacement; `overlap` retries a skipped match from its second character. */
function mask(text, pattern, instead, overlap = false) {
  const re = new RegExp(pattern.source, pattern.flags.includes('g') ? pattern.flags : `${pattern.flags}g`)
  let out = ''
  let copied = 0
  for (let found; (found = re.exec(text)); ) {
    const at = found.index
    const end = at + found[0].length
    const replaced = instead(text, at, end, found)
    if (replaced != null) {
      const stop = typeof replaced === 'string' ? end : replaced.end
      out += text.slice(copied, at) + (typeof replaced === 'string' ? replaced : replaced.text)
      copied = stop
      re.lastIndex = stop
    } else {
      re.lastIndex = overlap ? at + 1 : Math.max(at + 1, end)
    }
  }
  return out + text.slice(copied)
}

const wholeWord = (text, at, end) =>
  !/[A-Za-z0-9]/.test(text[at - 1] ?? '') && !/[A-Za-z0-9]/.test(text[end] ?? '')

/** The end of a Windows path after its drive and first separator: a quote, a forbidden character, or the next option. */
function drivePathEnd(text, start) {
  let end = start
  while (end < text.length) {
    const ch = text[end]
    if (`"'<>|*?:\t\r\n`.includes(ch)) break
    if (ch === ' ' && / --?[A-Za-z]/.test(text.slice(end, end + 4))) break
    end++
  }
  // A colon after a drive letter belongs to the path after this one (`C:\a D:\b`).
  if (
    text[end] === ':' &&
    /[A-Za-z]/.test(text[end - 1] ?? '') &&
    !/[A-Za-z0-9]/.test(text[end - 2] ?? '') &&
    /[\\/]/.test(text[end + 1] ?? '')
  ) {
    end--
  }
  return end
}

/** The path's folder goes; a file name at its end stays, so the log still says what failed. */
function pathTail(path, separator) {
  const at = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  const name = at < 0 ? '' : path.slice(at + 1)
  const after = /[,;)\]]| \(|\s\w+=/.exec(name)
  const kept = /\.[A-Za-z0-9]{1,8}(?:\W|$)/.test(name) ? name : after ? name.slice(after.index) : ''
  return kept ? `${FOLDER}${at < 0 ? separator : path[at]}${kept}` : FOLDER
}

/** The end of a POSIX path, up to a quote, newline or command-line option. */
function posixPathEnd(text, start) {
  let end = start
  while (end < text.length) {
    const ch = text[end]
    if (`"'\r\n<>|*?\t`.includes(ch)) break
    if (ch === ' ') {
      const rest = text.slice(end)
      if (/ --?[A-Za-z]/.test(rest.slice(0, 4)) || / \/(?:home|Users|root|var\/home|mnt\/)/.test(rest) || / [A-Za-z]:[\\/]/.test(rest)) break
    }
    end++
  }
  return end
}

/** Whether `value` is an IPv6 address, without the units of the log that happen to look like one (`05:38:17`, `::`). */
function isIPv6(value) {
  if (!value || value === '::') return false
  let body = value.startsWith('[') ? value.slice(1, value.endsWith(']') ? -1 : undefined) : value
  body = body.split('%')[0]
  body = body.replace(/(?<=:)(\d{1,3}(?:\.\d{1,3}){3})$/, (whole, v4) => {
    const parts = v4.split('.').map(Number)
    if (parts.some(n => n > 255)) return whole
    return `${((parts[0] << 8) | parts[1]).toString(16)}:${((parts[2] << 8) | parts[3]).toString(16)}`
  })
  const halves = body.split('::')
  if (halves.length > 2) return false
  const groups = halves.flatMap(half => (half === '' ? [] : half.split(':')))
  if (groups.length === 0 || groups.length > 8) return false
  if (halves.length === 1 && groups.length !== 8) return false
  if (halves.length === 2 && groups.length >= 8) return false
  return groups.every(group => /^[0-9A-Fa-f]{1,4}$/.test(group))
}

/** Windows and NT spell the same file under prefixes that hide the drive or the share. Bring them to plain paths first. */
function unwrapDevicePaths(text) {
  let out = text
  // `\\?\UNC\nas\share\...` and the other NT prefixes before UNC are network shares.
  out = out.replace(
    /(^|[\s"'=(\[])(?:\\\\\?\\|\\\\\.\\|\\\?\?\\|\\GLOBAL\?\?\\|\\GLOBALROOT\\)UNC[\\/]/gi,
    '$1\\\\',
  )
  // Chained NT prefixes before a drive letter: `\\?\C:\...`, `\GLOBALROOT\??\C:\...`, `\DosDevices\C:\...`.
  const prefix = /(^|[\s"'=(\[])(?:\\\\\?\\|\\\\\.\\|\\\?\?\\|\\GLOBAL\?\?\\|\\GLOBALROOT\\|\\DosDevices\\|\?\?\\|GLOBAL\?\?\\|DosDevices\\)(?=[A-Za-z]:|\\\?\?\\|\?\?\\|\\GLOBAL\?\?\\|GLOBAL\?\?\\|\\DosDevices\\|DosDevices\\)/gi
  for (;;) {
    const next = out.replace(prefix, '$1')
    if (next === out) break
    out = next
  }
  return out
}

/** `text` as bounded plain text for Discord, with identities and addresses taken out too. */
function safe(text, most, lines = false) {
  return plain(scrubLog(plain(text, most, lines)), most, lines)
}

/** The same privacy scrubbing as the launcher's `scrub.rs` and `tools/measure/analyze.py`, for a report sent to Discord. */
export function scrubLog(log) {
  let out = unwrapDevicePaths(log)
  // Full Windows paths on any drive, and NT device volumes: the user's folders and name go, Windows' own stay.
  out = mask(out, /(?:\\(?:GLOBALROOT\\)?Device\\HarddiskVolume\d+|\b[A-Za-z]:)[\\/]/gi, (text, at, end) => {
    const stop = drivePathEnd(text, end)
    const path = text.slice(at, stop)
    if (/^[a-z]:[\\/]+(?:windows|program files(?: \(x86\))?)[\\/]/i.test(path)) return null
    return { text: pathTail(path, '\\'), end: stop }
  })
  // Paths rooted at the current drive (`\Users\Frank\...`).
  out = mask(out, /(^|[\s"'=(\[])\\Users[\\/]/gi, (text, _at, end, found) => {
    const prefix = found[1]
    const stop = drivePathEnd(text, end)
    return { text: prefix + pathTail(text.slice(end, stop), '\\'), end: stop }
  })
  // Network shares.
  out = mask(out, /(^|[\s"'=(\[])[\\]{2}[\w$-][^\\/"<>|*?:\t]*[\\/][^"<>|*?:\t]*/g, (text, _at, _end, found) => {
    const prefix = found[1]
    const path = found[0].slice(prefix.length)
    return prefix + pathTail(path, '\\')
  })
  // POSIX home folders, including WSL's under /mnt.
  out = mask(
    out,
    /(?<![\w:/.~-])\/(?:home|Users|root|var\/home|mnt\/[a-z]\/Users)(?=\/|[\s"']|$)/g,
    (text, at) => {
      const end = posixPathEnd(text, at)
      const path = text.slice(at, end)
      const name = path.slice(path.lastIndexOf('/') + 1)
      return {
        text: /\.[A-Za-z0-9]{1,8}(?:\W|$)/.test(name) ? `${FOLDER}/${name}` : FOLDER,
        end,
      }
    },
  )
  if (out.includes('@')) {
    out = out.replace(/[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,255}\.[A-Za-z]{2,}/g, '<e-mail>')
  }
  // Named and shaped credentials, and long mixed tokens.
  out = out.replace(
    /\b([\w-]*(?:token|secret|password|passwd|passphrase|api[_-]?key|authorization|cookie)s?"?\s*[=:]\s*)(?:(?:bearer|basic)\s+)?(?:"[^"]*"|'[^']*'|[^\s,;]+)/gi,
    '$1<removed>',
  )
  out = out.replace(
    /\bbearer\s+\S+|:\/\/[^/\s@]+@|\bgh[opsur]_\w{16,}|\bgithub_pat_\w+|\beyJ[\w-]{8,}(?:\.[\w-]+){1,2}|\b[\w-]{20,}\.[\w-]{5,}\.[\w-]{20,}|\bS-1-\d+(?:-\d+)+|\b[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\b/gi,
    '<removed>',
  )
  out = out.replace(/[\w-]{32,}/g, found =>
    found.split(['_', '-']).some(part => part.length >= 12 && /\d/.test(part) && /[A-Za-z]/.test(part))
      ? '<removed>'
      : found,
  )
  // IPv6, with brackets, ports and zone ids, then IPv4 and MAC addresses.
  const alone = (text, at, end) =>
    wholeWord(text, at, end) && !text[at - 1]?.match(/[.:_]/) && !text[end]?.match(/[:_]/)
  out = mask(out, /\[?[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7}(?:(?:\.\d{1,3}){3})?(?:%\w+)?(?:\](?::\d{1,5})?)?/g, (text, at, end) => {
    const found = text.slice(at, end)
    const address = found.replace(/^\[/, '').split(/[\]%]/)[0]
    return alone(text, at, end) && isIPv6(address) ? ADDRESS : null
  }, true)
  out = mask(out, /\d{1,3}(?:\.\d{1,3}){3}(?::\d{1,5})?/g, (text, at, end) => {
    // A version (`v2.9.0.0`) or part of a longer number is not an address.
    const longer = /[\d.vV]$/.test(text.slice(0, at)) || /^\d/.test(text.slice(end))
    const numbers = text.slice(at, end).split(':')[0]
    return !longer && numbers.split('.').every(n => Number(n) <= 255) ? ADDRESS : null
  }, true)
  out = mask(out, /[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}/g, (text, at, end) =>
    alone(text, at, end) ? ADDRESS : null, true)
  return out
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
  const title = safe(report.title, 90)
  if (!title) return null
  // The end of a log says more than its beginning.
  const log = typeof report.log === 'string' ? report.log.slice(-MAX_LOG) : ''
  return {
    version: v,
    bug,
    title,
    pc: safe(report.pc, 800, true),
    said: safe(report.said, 900, true),
    reply: safe(report.reply, 40),
    log: scrubLog(log.replace(/\u0000/g, '')).slice(-MAX_LOG),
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
      title: known?.title ?? safe(report.title, 90),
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
        name: safe(bug.title, 90),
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
    // Reported again: it is to be looked into again. (The report is in: a mark that stays is no failure.)
    if (known?.message === message) await this.discord(`${channel}/messages/${message}/${DONE}`, 'DELETE').catch(() => {})
    return { status: 200, number: bug.reports }
  }

  /** A report with no crash: a message of its own, named by what the player wrote. They used to share one message, where
   *  nobody saw the next ones come. */
  async writeByHand(report, channel, shown) {
    const number = this.sql.exec('SELECT last FROM numbers WHERE name = ?', BY_HAND).toArray()[0].last + 1
    const about = safe(report.said, 60)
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
    const thread = await this.discord(`${channel}/messages/${message}/threads`, 'POST', { name: safe(title, 100), auto_archive_duration: 10080 })
    if (!thread.ok) return { status: 503 }
    const told = await this.tell(message, report, number)
    return told.ok ? { status: 200, number } : { status: 503 }
  }

  /** One report, in the thread of `message`, with its log as a file. */
  tell(message, report, number) {
    const body = new FormData()
    body.set('payload_json', JSON.stringify(entry(report, number)))
    if (report.log) {
      const log = scrubLog(report.log).slice(-MAX_LOG)
      body.set('files[0]', new Blob([log], { type: 'text/plain' }), `report-${number}.txt`)
    }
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
      signal: AbortSignal.timeout(PATIENCE_MS),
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
  return { content: `\`${safe(bug.title, 90)}\`\n**${reports}** · ${versions} · last <t:${at}:R>`, allowed_mentions: nobody }
}

/** One report, in its bug's thread. */
export function entry(report, number) {
  const reply = safe(report.reply, 40)
  const said = safe(report.said, 900, true)
  const pc = safe(report.pc, 800, true)
  const parts = [`**#${number}** · ${report.version}${reply ? ` · answer to \`${reply}\`` : ''}`]
  if (said) parts.push(`\`\`\`\n${said}\n\`\`\``)
  if (pc) parts.push(`\`\`\`\n${pc}\n\`\`\``)
  return { content: parts.join('\n'), allowed_mentions: nobody }
}
