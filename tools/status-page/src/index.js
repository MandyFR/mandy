// The numbers of Mandy's status page (public/index.html). They are gathered away from Mandy's server, so that the page is there when that server is
// not: every minute the services are asked from outside, as anybody would. What only the server can tell (its past, its defences, its backups) is
// taken from it while it answers. The shape of the answer is the one the server's own page gives.

const HALF_HOUR = 1800
const DAY = 86_400
/** The bars on the page: half hours of a day. */
const BARS = 48
/** Looks in a row without an answer before a service counts as down: one lost answer is not a failure. */
const LOOKS = 2
const PATIENCE_MS = 10_000
/** Past this, whoever opens the page has the services asked: the clock that does it each minute can be late. */
const LATE = 100
const COUNTED_EVERY = 600
/** `d` of the page: how long, and the step of what the server keeps of it. */
const SPANS = { '1h': 3600, '24h': DAY, '7j': 7 * DAY, '30j': 30 * DAY }
const ORDER = ['maj', 'copies', 'forge', 'joueurs', 'site', 'protection', 'sauvegarde']
/** Only the server sees these. */
const ITS_OWN = ['maj', 'protection', 'sauvegarde']
const PROGRAMS = /\.(zip|exe|pkg)$/

/** `WATCH` and `RELEASES`: "id|https://its.address/", with ";" between two. */
export const places = setting =>
  (setting ?? '')
    .split(';')
    .map(one => one.trim().split('|'))
    .filter(([id, url]) => id && /^https:\/\//.test(url ?? ''))

const whole = v => Number.isSafeInteger(v) && v >= 0
const newer = (a, b) => {
  const [x, y] = [a, b].map(v => v.split('.').map(Number))
  return y[0] - x[0] || y[1] - x[1] || (y[2] ?? 0) - (x[2] ?? 0) || 0
}

export class Looks {
  constructor(ctx, env) {
    this.env = env
    this.sql = ctx.storage.sql
    this.now = () => Math.floor(Date.now() / 1000)
    this.send = (url, init) => fetch(url, init)
    this.sql.exec('CREATE TABLE IF NOT EXISTS lost (id TEXT NOT NULL, since INTEGER NOT NULL, until INTEGER, looks INTEGER NOT NULL, PRIMARY KEY (id, since)) WITHOUT ROWID')
    this.sql.exec('CREATE TABLE IF NOT EXISTS kept (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID')
    // A day of players is one row, [time, players] for each minute: what is read is counted in rows.
    this.sql.exec('CREATE TABLE IF NOT EXISTS played (day INTEGER PRIMARY KEY, points TEXT NOT NULL)')
    this.said = new Map()
  }

  kept(key) {
    return JSON.parse(this.sql.exec('SELECT value FROM kept WHERE key = ?', key).toArray()[0]?.value ?? 'null')
  }

  keep(key, value) {
    this.sql.exec('INSERT INTO kept VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value', key, JSON.stringify(value))
  }

  async ask(url) {
    const response = await this.send(url, { headers: { 'user-agent': 'mandy-status' }, signal: AbortSignal.timeout(PATIENCE_MS) })
    // Sent on to another host, as while the site is down, is not an answer of the service's own.
    if (!response.ok || (response.url && new URL(response.url).host !== new URL(url).host)) throw new Error(`${response.status}`)
    return response
  }

  async answers(url) {
    try {
      await (await this.ask(url)).body?.cancel()
      return true
    } catch {
      return false
    }
  }

  async json(url) {
    try {
      return await (await this.ask(url)).json()
    } catch {
      return null
    }
  }

  async players() {
    try {
      const response = await this.env.COUNT.fetch('https://count/v1/now', { signal: AbortSignal.timeout(PATIENCE_MS) })
      const { playing, today, everyone, since, days } = await response.json()
      if (!response.ok || !whole(playing) || !whole(today)) return null
      return [playing, today, everyone, since, (days ?? []).filter(d => d[0] >= (since ?? ''))]
    } catch {
      return null
    }
  }

  /** Points of players, put into their days; one that is there already stays. */
  play(points) {
    const days = new Map()
    for (const [t, n] of points) if (whole(t) && whole(n)) days.set(Math.floor(t / DAY), [...(days.get(Math.floor(t / DAY)) ?? []), [t, n]])
    for (const [day, more] of days) {
      const has = JSON.parse(this.sql.exec('SELECT points FROM played WHERE day = ?', day).toArray()[0]?.points ?? '[]')
      const all = [...new Map([...more, ...has])].sort((a, b) => a[0] - b[0])
      this.sql.exec('INSERT INTO played VALUES (?, ?) ON CONFLICT (day) DO UPDATE SET points = excluded.points', day, JSON.stringify(all))
    }
  }

  async look() {
    const at = this.now()
    const begun = this.kept('begun') ?? at
    this.keep('begun', begun)
    const [players, ...seen] = await Promise.all([this.players(), ...places(this.env.WATCH).map(async ([id, url]) => [id, await this.answers(url)])])
    const up = Object.fromEntries(seen)
    const half = Math.floor(at / HALF_HOUR) * HALF_HOUR
    const halves = this.kept('halves') ?? {}
    // Both copies are one line of the page.
    const all = [['copies', up.github !== false && up.gtahub !== false], ['forge', up.forge], ['joueurs', players !== null], ['site', up.site]]
    const known = new Set()
    for (const [id, good] of all) {
      const mine = (halves[id] ??= {})
      if (Object.values(mine).some(([ok]) => ok > 0)) known.add(id)
      const [ok, looks] = mine[half] ?? [0, 0]
      mine[half] = [ok + Number(good), looks + 1]
      for (const h in mine) if (h <= half - BARS * HALF_HOUR) delete mine[h]
      const open = this.sql.exec('SELECT since, looks FROM lost WHERE id = ? AND until IS NULL', id).toArray()[0]
      if (!good && open) this.sql.exec('UPDATE lost SET looks = looks + 1 WHERE id = ? AND since = ?', id, open.since)
      // One that never answered yet is down at once, and since the work that was announced began.
      else if (!good) this.sql.exec('INSERT INTO lost VALUES (?, ?, NULL, ?)', id, known.has(id) ? at : Math.min(at, Date.parse(this.env.NOTICE_FROM ?? '') / 1000 || at), known.has(id) ? 1 : LOOKS)
      else if (open?.looks < LOOKS) this.sql.exec('DELETE FROM lost WHERE id = ? AND since = ?', id, open.since)
      else if (open) this.sql.exec('UPDATE lost SET until = ? WHERE id = ? AND since = ?', at, id, open.since)
    }
    this.keep('halves', halves)
    if (players) this.play([[Math.floor(at / 60) * 60, players[0]]])
    this.keep('looked', { at, players })
    if (up.site && this.env.ITS_OWN) await this.fromTheServer(begun)
    if (players) {
      const record = this.kept('record')
      if (record && players[0] > record[0]) this.keep('record', [players[0], at])
    }
    if (at - (this.kept('counted') ?? 0) >= COUNTED_EVERY) await this.downloads(at)
    this.sql.exec('DELETE FROM played WHERE day < ?', Math.floor(at / DAY) - 400)
    this.sql.exec('DELETE FROM lost WHERE until < ?', at - 31 * DAY)
    this.said.clear()
  }

  /** What the server's own page tells: the lines that only it can see, each time; and, once, all that was before this page. */
  async fromTheServer(begun) {
    const said = await this.json(`${this.env.ITS_OWN}?d=24h`)
    if (!Array.isArray(said?.services)) return
    this.keep('its own', said.services.filter(s => ITS_OWN.includes(s[0])))
    if (this.kept('past')) return
    const longer = [said, ...(await Promise.all(['7j', '30j'].map(d => this.json(`${this.env.ITS_OWN}?d=${d}`))))]
    if (!longer.every(s => Array.isArray(s?.enjeu))) return
    this.before(longer, begun)
    this.keep('past', true)
  }

  /** What the server's page said for some lengths of time, the finest first: a day by five minutes, a week by half hours, a month by two hours. */
  before(longer, begun) {
    const [said] = longer
    let before = begun
    for (const { enjeu } of longer) {
      this.play(enjeu.filter(([t]) => t < before))
      before = Math.min(before, enjeu[0]?.[0] ?? before)
    }
    const most = [this.kept('record'), said.record, ...this.points(said.maintenant)].filter(r => Array.isArray(r) && r.every(whole))
    if (most.length) this.keep('record', most.reduce((a, b) => (b[0] > a[0] ? b : a)))
    const halves = this.kept('halves') ?? {}
    const last = Math.floor(said.maintenant / HALF_HOUR) * HALF_HOUR
    for (const [id, , bars] of said.services)
      if (halves[id]) bars.forEach((v, i) => v !== null && (halves[id][last - (BARS - 1 - i) * HALF_HOUR] ??= [v, 100]))
    this.keep('halves', halves)
    for (const [id, since, until] of said.pannes ?? [])
      if (whole(since) && whole(until) && since < begun) this.sql.exec('INSERT OR IGNORE INTO lost VALUES (?, ?, ?, ?)', String(id), since, until, LOOKS)
  }

  /** The players of the last month, as [players, time]. */
  points(now) {
    return this.sql.exec('SELECT points FROM played WHERE day >= ?', Math.floor((now - 30 * DAY) / DAY)).toArray().flatMap(r => JSON.parse(r.points)).map(([t, n]) => [n, t])
  }

  async downloads(at) {
    const taken = this.kept('taken') ?? {}
    await Promise.all(
      places(this.env.RELEASES).map(async ([id, url]) => {
        const said = await this.json(url)
        if (!Array.isArray(said) || !said.length) return
        const out = said.filter(r => !r.draft)
        taken[id] = Object.fromEntries(out.map(r => [r.tag_name.replace(/^v/, ''), r.assets.filter(a => PROGRAMS.test(a.name)).reduce((n, a) => n + a.download_count, 0)]))
        const latest = out.find(r => !r.prerelease)?.tag_name.replace(/^v/, '')
        if (latest) this.keep(`latest ${id}`, latest)
      }),
    )
    this.keep('taken', taken)
    this.keep('counted', at)
    // Since the day began (UTC, as on the server's page): only between two counts of all the places.
    const { total, partial } = this.taken()
    const day = Math.floor(at / DAY)
    if (!partial && this.kept('today')?.day !== day) this.keep('today', { day, from: total, whole: this.kept('today')?.day === day - 1 })
  }

  taken() {
    const taken = this.kept('taken') ?? {}
    const by = {}
    for (const versions of Object.values(taken)) for (const [v, n] of Object.entries(versions)) by[v] = (by[v] ?? 0) + n
    const total = Object.values(by).reduce((a, b) => a + b, 0)
    return { by, total: Object.keys(taken).length ? total : null, partial: places(this.env.RELEASES).some(([id]) => !taken[id]) }
  }

  /** All the page shows for the time asked. */
  state(d) {
    const now = this.now()
    const { at = 0, players = null } = this.kept('looked') ?? {}
    const from = now - SPANS[d]
    const all = this.sql.exec('SELECT points FROM played WHERE day >= ? ORDER BY day', Math.floor((now - 30 * DAY) / DAY)).toArray().flatMap(r => JSON.parse(r.points))
    const first = all[0]?.[0] ?? now
    const span = Math.min(SPANS[d], now - first)
    const step = span <= 10_800 ? 60 : span <= 100_000 ? 300 : span <= 700_000 ? 1800 : 7200
    const curve = new Map()
    for (const [t, n] of all) if (t >= from) curve.set(Math.floor(t / step) * step, Math.max(n, curve.get(Math.floor(t / step) * step) ?? 0))
    const lost = this.sql.exec('SELECT id, since, until FROM lost WHERE looks >= ? AND since >= ? ORDER BY since DESC LIMIT 40', LOOKS, now - 30 * DAY).toArray()
    const down = new Set(lost.filter(l => l.until === null).map(l => l.id))
    const halves = this.kept('halves') ?? {}
    const last = Math.floor(now / HALF_HOUR) * HALF_HOUR
    const lines = new Map(
      ['copies', 'forge', 'joueurs', 'site'].map(id => {
        const bars = Array.from({ length: BARS }, (_, i) => {
          const [ok, looks] = halves[id]?.[last - (BARS - 1 - i) * HALF_HOUR] ?? []
          return looks ? Math.round((1000 * ok) / looks) / 10 : null
        })
        return [id, [id, !down.has(id), bars]]
      }),
    )
    // What only the server sees is not known while it is down.
    if (!down.has('site')) for (const line of this.kept('its own') ?? []) lines.set(line[0], line)
    const { by, total, partial } = this.taken()
    const versions = Object.entries(by).sort((a, b) => newer(a[0], b[0]))
    const rest = versions.slice(4).reduce((n, [, c]) => n + c, 0)
    const latest = places(this.env.RELEASES).map(([id]) => this.kept(`latest ${id}`)).filter(Boolean).sort(newer)[0]
    const today = this.kept('today')
    const until = Date.parse(this.env.NOTICE_UNTIL ?? '') / 1000
    return {
      maintenant: at || now,
      de: from,
      services: ORDER.filter(id => lines.has(id)).map(id => lines.get(id)),
      joueurs: players,
      enjeu: [...curve],
      pasj: step,
      pic: now - first >= DAY - 3600 ? Math.max(...all.filter(p => p[0] >= now - DAY).map(p => p[1])) : null,
      record: this.kept('record'),
      pannes: lost.map(l => [l.id, l.since, l.until]),
      version: latest ? [latest, by[latest] ?? 0] : null,
      total,
      partiel: partial,
      parversion: [...versions.slice(0, 4), ...(rest ? [['', rest]] : [])],
      pris: today?.whole && today.day === Math.floor(now / DAY) ? total - today.from : null,
      avis: down.has('site') && now < until ? { fr: this.env.NOTICE_FR ?? '', en: this.env.NOTICE_EN ?? '' } : null,
      prive: false,
    }
  }

  async fetch(request) {
    const url = new URL(request.url)
    const late = this.now() - (this.kept('looked')?.at ?? 0) >= LATE
    // One look at a time, however many ask.
    if (late || url.pathname === '/look') await (this.looking ??= this.look().finally(() => (this.looking = null)))
    const d = url.searchParams.get('d')
    if (!this.said.has(d)) this.said.set(d, JSON.stringify(this.state(d)))
    return new Response(this.said.get(d), { headers: { 'content-type': 'application/json' } })
  }
}

export default {
  async scheduled(event, env) {
    await env.LOOKS.get(env.LOOKS.idFromName('page')).fetch('https://status/look?d=24h')
  },

  /** Only what is not a file of `public` comes here. */
  async fetch(request, env) {
    const url = new URL(request.url)
    if (url.pathname !== '/etat/donnees') return new Response('Not found', { status: 404 })
    if (request.method !== 'GET') return new Response(null, { status: 405, headers: { allow: 'GET' } })
    const asked = url.searchParams.get('d')
    const d = Object.hasOwn(SPANS, asked ?? '') ? asked : '24h'
    const said = await env.LOOKS.get(env.LOOKS.idFromName('page')).fetch(`https://status/?d=${d}`)
    return new Response(said.body, { headers: { 'content-type': 'application/json', 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' } })
  },
}
