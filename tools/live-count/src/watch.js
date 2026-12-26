// Looks at Mandy's own pages from outside, every two minutes, and tells the team when one no longer answers and when it
// is back. It runs where the counts do and not on Mandy's server, so that it still speaks when that server does not.

const DISCORD = 'https://discord.com/api/v10/channels/'
const CHANNEL = /^\d{17,20}$/
/** Looks in a row without an answer before it is said: one lost answer is not a failure. */
const LOOKS = 2
const PATIENCE_MS = 10_000

/** `WATCH`: "a name|https://its.page/", with ";" between two. */
export const pages = setting =>
  (setting ?? '')
    .split(';')
    .map(page => page.trim().split('|'))
    .filter(([name, url]) => name && /^https:\/\//.test(url ?? ''))

const minutes = ms => {
  const n = Math.max(1, Math.round(ms / 60_000))
  return n < 60 ? `${n} minute${n > 1 ? 's' : ''}` : `${Math.floor(n / 60)} h ${String(n % 60).padStart(2, '0')}`
}

export class Watch {
  constructor(kept, keep, env, clock, send) {
    Object.assign(this, { kept, keep, env, now: clock, send })
  }

  async answers(url) {
    try {
      const response = await this.send(url, { method: 'GET', headers: { 'user-agent': 'mandy-garde' }, signal: AbortSignal.timeout(PATIENCE_MS) })
      return response.ok
    } catch {
      return false
    }
  }

  async look() {
    const channel = this.env.CHANNEL_ALERTS || this.env.CHANNEL_REPORTS || ''
    const all = pages(this.env.WATCH)
    if (!CHANNEL.test(channel) || !this.env.DISCORD_BOT_TOKEN || !all.length) return
    const at = this.now()
    const seen = await Promise.all(all.map(async ([name, url]) => ({ name, up: await this.answers(url), was: JSON.parse(this.kept(`page ${name}`) ?? 'null') })))
    this.keep('looked', JSON.stringify({ at, pages: Object.fromEntries(seen.map(p => [p.name, p.up])) }))
    const lost = []
    const back = []
    for (const page of seen) {
      if (page.up) {
        if (page.was?.told) back.push(page)
        else if (page.was) this.keep(`page ${page.name}`, 'null')
      } else {
        page.is = { since: page.was?.since ?? at, looks: (page.was?.looks ?? 0) + 1, told: page.was?.told ?? false }
        if (page.is.looks >= LOOKS && !page.is.told) lost.push(page)
        this.keep(`page ${page.name}`, JSON.stringify(page.is))
      }
    }
    // Said is said only once Discord took it; otherwise the next look says it.
    if (lost.length) {
      const since = Math.floor(Math.min(...lost.map(p => p.is.since)) / 1000)
      const many = lost.length > 1
      if (await this.tell(channel, `@here 🔴 **${lost.map(p => p.name).join(' et ')} ne répond${many ? 'ent' : ''} plus** depuis <t:${since}:t>.`, true))
        for (const p of lost) this.keep(`page ${p.name}`, JSON.stringify({ ...p.is, told: true }))
    }
    if (back.length) {
      const long = minutes(at - Math.min(...back.map(p => p.was.since)))
      const many = back.length > 1
      if (await this.tell(channel, `🟢 **${back.map(p => p.name).join(' et ')} répond${many ? 'ent' : ''} de nouveau**, après ${long}.`, false))
        for (const p of back) this.keep(`page ${p.name}`, 'null')
    }
  }

  async tell(channel, content, everybody) {
    try {
      const response = await this.send(`${DISCORD}${channel}/messages`, {
        method: 'POST',
        headers: { authorization: `Bot ${this.env.DISCORD_BOT_TOKEN}`, 'content-type': 'application/json' },
        body: JSON.stringify({ content, allowed_mentions: { parse: everybody ? ['everyone'] : [] } }),
      })
      if (!response.ok) console.error(`discord: ${response.status} for an alert`)
      return response.ok
    } catch (error) {
      console.error(`alert: ${error?.name ?? 'error'}`)
      return false
    }
  }
}
