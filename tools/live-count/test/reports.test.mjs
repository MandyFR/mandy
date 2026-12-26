// node --test tools/live-count/test/reports.test.mjs   (needs Node 22.13+; no account, no network)
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker from '../src/index.js'
import { ANSWER, Reports, entry, headline, readReport, withoutNames } from '../src/reports.js'

const CHANNEL = '100000000000000009'
const ENV = { DISCORD_BOT_TOKEN: 'secret-token', CHANNEL_REPORTS: CHANNEL }
const REPORT = { v: '2.2.0', bug: 'crash:nvwgf2umx.dll+1a2b', title: 'Crash in nvwgf2umx.dll', pc: 'RTX 4060, 591.10', log: 'line 1\nline 2' }

function desk(env = ENV) {
  const db = new DatabaseSync(':memory:')
  const sql = {
    exec(query, ...values) {
      const statement = db.prepare(query)
      const rows = /^SELECT/.test(query) ? statement.all(...values) : (statement.run(...values), [])
      return { toArray: () => rows }
    },
  }
  let made = 0
  const box = {
    at: Date.UTC(2026, 11, 22, 11, 0, 0),
    sent: [],
    fail: () => null,
    async send(url, init) {
      assert.equal(init.headers.authorization, 'Bot secret-token')
      const form = init.body instanceof FormData
      const said = form ? JSON.parse(init.body.get('payload_json')) : JSON.parse(init.body)
      const file = form ? init.body.get('files[0]') : null
      const path = url.replace('https://discord.com/api/v10/channels/', '')
      box.sent.push({ path, method: init.method, said, file: file && { name: file.name, text: await file.text() } })
      const failed = box.fail(path, init.method)
      if (failed) return failed
      return Response.json({ id: String(200000000000000000n + BigInt(++made)) })
    },
  }
  box.sql = sql
  box.wake = () => void (box.reports = new Reports(sql, env, () => box.at, box.send))
  box.wake()
  box.take = (report = REPORT, from = '192.0.2.1') => box.reports.take(readReport(JSON.stringify(report)), from)
  return box
}

test('a report is read for what it may hold', () => {
  const read = readReport(JSON.stringify({ ...REPORT, said: 'I drove\r\nfast', reply: 'tony', user: 'C:\\Users\\x' }))
  assert.deepEqual(read, {
    version: '2.2.0',
    bug: REPORT.bug,
    title: REPORT.title,
    pc: REPORT.pc,
    said: 'I drove\nfast',
    reply: 'tony',
    log: REPORT.log,
  })
  for (const bad of ['', 'null', '[]', '{}', '{"v":"2.2.0"}', '{"v":"2.2.0","bug":"A B","title":"x"}', '{"v":"x","bug":"abc","title":"x"}'])
    assert.equal(readReport(bad), null, bad)
  assert.equal(readReport(JSON.stringify({ ...REPORT, title: ' \u0007 ' })), null)
  assert.equal(readReport(JSON.stringify({ ...REPORT, log: 'x'.repeat(200_000) })), null)
})

test('nothing in it leaves its block, mentions anybody or hides', () => {
  const read = readReport(
    JSON.stringify({ ...REPORT, title: '`@everyone`\n[a](http://x)', said: '```\n@here \u202egpj', reply: '<@1>`' }),
  )
  assert.equal(read.title, "'@everyone' [a](http://x)")
  assert.equal(read.said, "'''\n@here  gpj")
  const said = entry(read, 1)
  assert.deepEqual(said.allowed_mentions, { parse: [] })
  assert.equal(said.content.split('```').length, 5, 'two blocks, none opened from inside')
  assert.deepEqual(headline({ title: read.title, reports: 1, first: '2.2.0', last: '2.2.0' }, 5).allowed_mentions, { parse: [] })
  const long = entry(readReport(JSON.stringify({ ...REPORT, said: 'a'.repeat(9000), pc: 'b'.repeat(9000) })), 1)
  assert.ok(long.content.length <= 2000 && long.content.endsWith('```'))
})

test('one message a bug, one thread, and its reports inside', async () => {
  const box = desk()
  assert.deepEqual(await box.take(), { status: 200, number: 1 })
  const message = '200000000000000001'
  assert.deepEqual(
    box.sent.map(s => [s.method, s.path]),
    [
      ['POST', `${CHANNEL}/messages`],
      ['POST', `${CHANNEL}/messages/${message}/threads`],
      ['POST', `${message}/messages`],
    ],
  )
  assert.match(box.sent[0].said.content, /^`Crash in nvwgf2umx\.dll`\n\*\*1 report\*\* · 2\.2\.0 · last <t:\d+:R>$/)
  assert.deepEqual(box.sent[2].file, { name: 'report-1.txt', text: REPORT.log })
  box.sent.length = 0
  assert.deepEqual(await box.take({ ...REPORT, v: '2.2.1', log: undefined }, '192.0.2.2'), { status: 200, number: 2 })
  assert.deepEqual(
    box.sent.map(s => [s.method, s.path]),
    [
      ['PATCH', `${CHANNEL}/messages/${message}`],
      ['POST', `${message}/messages`],
    ],
  )
  assert.match(box.sent[0].said.content, /\*\*2 reports\*\* · 2\.2\.0 to 2\.2\.1/)
  assert.equal(box.sent[1].file, null)
})

test('two first reports of a bug at once make one message', async () => {
  const box = desk()
  const both = await Promise.all([box.take(REPORT, '192.0.2.1'), box.take(REPORT, '192.0.2.2')])
  assert.deepEqual(both.map(b => b.number), [1, 2])
  assert.equal(box.sent.filter(s => s.path.endsWith('/threads')).length, 1)
})

test('each report without a crash has a message of its own, numbered on', async () => {
  const box = desk()
  // Those of before shared one message: they count.
  const old = { bug: 'manual', message: '200000000000000099', reports: 3 }
  box.sql.exec('INSERT INTO bugs VALUES (?, ?, ?, ?, ?, ?, ?)', old.bug, old.message, old.reports, 'Sent by a player', '2.2.0', '2.2.0', 1)
  box.sql.exec('DELETE FROM numbers')
  box.wake()
  const byHand = { ...REPORT, bug: 'manual', title: 'Sent by a player' }
  assert.deepEqual(await box.take({ ...byHand, said: 'the light stops\nat `a quarter` of the screen' }), { status: 200, number: 4 })
  assert.deepEqual(box.sent.map(({ path, method }) => [method, path.replace(/2\d{17}/, 'ID')]), [
    ['POST', `${CHANNEL}/messages`],
    ['POST', `${CHANNEL}/messages/ID/threads`],
    ['POST', 'ID/messages'],
  ])
  assert.match(box.sent[0].said.content, /^`Report 4: the light stops at 'a quarter' of the screen`\n\*\*1 report\*\*/)
  assert.equal(box.sent[1].said.name, "Report 4: the light stops at 'a quarter' of the screen")
  assert.match(box.sent[2].said.content, /^\*\*#4\*\*/)
  assert.equal(box.sent[2].file.name, 'report-4.txt')
  // The next one: another message, not an edit of the first.
  box.sent.length = 0
  assert.deepEqual(await box.take({ ...byHand, said: 'x'.repeat(900) }), { status: 200, number: 5 })
  assert.equal(box.sent.filter(({ method }) => method !== 'POST').length, 0)
  assert.ok(box.sent[1].said.name.length <= 100, 'Discord takes a thread name of 100 characters')
  assert.deepEqual(await box.take(byHand), { status: 200, number: 6 })
  assert.match(box.sent.at(-1).said.content, /^\*\*#6\*\*/)
  // Each is kept under a name of its own, so each can be marked as looked into.
  const kept = box.sql.exec('SELECT bug FROM bugs ORDER BY bug').toArray()
  assert.deepEqual(kept.map(({ bug }) => bug), ['manual', 'manual-4', 'manual-5', 'manual-6'])
  // One Discord refused is not counted.
  box.fail = () => new Response('', { status: 500 })
  assert.deepEqual(await box.take({ ...byHand, said: 'again' }, '192.0.2.7'), { status: 503 })
  box.fail = () => null
  assert.deepEqual(await box.take({ ...byHand, said: 'again' }, '192.0.2.7'), { status: 200, number: 7 })
})

test('a deleted message comes back with its count', async () => {
  const box = desk()
  await box.take()
  box.fail = (_path, method) => (method === 'PATCH' ? new Response(null, { status: 404 }) : null)
  assert.deepEqual(await box.take(), { status: 200, number: 2 })
  assert.equal(box.sent.filter(s => s.path.endsWith('/threads')).length, 2)
})

test('Discord refusing is said, and the next report goes on', async () => {
  const box = desk()
  const log = console.error
  const said = []
  console.error = text => said.push(text)
  try {
    box.fail = () => new Response(null, { status: 500 })
    assert.deepEqual(await box.take(), { status: 503 })
    box.fail = () => {
      throw new TypeError('no route')
    }
    await assert.rejects(box.take())
  } finally {
    console.error = log
  }
  assert.deepEqual(said, ['discord: 500 for a report'])
  box.fail = () => null
  assert.deepEqual(await box.take(), { status: 200, number: 1 })
})

test('an address sends four in an hour, everybody four hundred in a day', async () => {
  const box = desk()
  for (let i = 0; i < 4; i++) assert.equal((await box.take()).status, 200)
  assert.equal((await box.take()).status, 429)
  box.at += 3_600_000
  assert.equal((await box.take()).status, 200)
  for (let i = 0; i < 395; i++) await box.take(REPORT, `198.51.100.${i}`)
  assert.equal((await box.take(REPORT, '203.0.113.1')).status, 429)
  box.at += 26 * 3_600_000
  assert.equal((await box.take(REPORT, '203.0.113.1')).status, 200)
})

test('nobody sends a report under a name given here, and the numbers only go up', async () => {
  const byHand = { ...REPORT, bug: 'manual', title: 'Sent by a player', said: 'hello' }
  for (const bug of ['manual-3', 'manual-1', 'manual-x'])
    assert.equal(readReport(JSON.stringify({ ...REPORT, bug })), null, bug)
  const box = desk()
  // One that came in under such a name before they were refused, above the next number.
  box.sql.exec('INSERT INTO bugs VALUES (?, ?, 1, ?, ?, ?, ?)', 'manual-3', '200000000000000098', 'taken', '2.2.0', '2.2.0', 1)
  box.sql.exec('DELETE FROM numbers')
  box.wake()
  assert.deepEqual(await box.take(byHand), { status: 200, number: 4 })
  assert.deepEqual(await box.take(byHand), { status: 200, number: 5 })
  // A row gone does not give its number again, nor does a new start.
  box.sql.exec("DELETE FROM bugs WHERE bug = 'manual-5'")
  box.wake()
  assert.deepEqual(await box.take(byHand), { status: 200, number: 6 })
})

test('a report counts once something of it is in the channel', async () => {
  for (const bug of [REPORT.bug, 'manual']) {
    const box = desk()
    // The message goes through, its thread does not.
    box.fail = path => (path.endsWith('/threads') ? new Response('', { status: 400 }) : null)
    const said = []
    for (let i = 0; i < 30; i++) said.push((await box.take({ ...REPORT, bug }, `192.0.2.${i % 5}`)).status)
    const messages = box.sent.filter(({ path, method }) => method === 'POST' && path === `${CHANNEL}/messages`).length
    assert.ok(messages <= 20, `${messages} messages from five addresses`)
    assert.equal(box.sql.exec('SELECT SUM(reports) AS n FROM sent').toArray()[0].n, 20)
    assert.equal(said.filter(status => status === 429).length, 10)
  }
})

test('many addresses together are stopped too', async () => {
  const box = desk()
  box.fail = () => new Response('', { status: 503 })
  let refused = 0
  for (let i = 0; i < 400; i++) refused += (await box.take(REPORT, `2001:db8:0:${i}::/64`)).status === 429
  assert.equal(refused, 100)
})

test('one address alone does not shut the door on the others', async () => {
  const box = desk()
  box.fail = () => new Response('', { status: 503 })
  for (let i = 0; i < 400; i++) await box.take(REPORT, '192.0.2.66')
  box.fail = () => null
  assert.equal((await box.take(REPORT, '192.0.2.1')).status, 200)
})

test('Discord never answering holds nobody for long, and few wait with it', async () => {
  const box = desk()
  const real = AbortSignal.timeout
  AbortSignal.timeout = ms => (assert.ok(ms <= 10_000), real.call(AbortSignal, 5))
  try {
    const answers = box.reports.send
    box.reports.send = (url, init) =>
      new Promise((_, reject) => init.signal.addEventListener('abort', () => reject(init.signal.reason)))
    const said = await Promise.all(Array.from({ length: 30 }, (_, i) => box.take(REPORT, `192.0.2.${i}`)))
    assert.ok(said.every(({ status }) => status === 503))
    box.reports.send = answers
    assert.equal(box.reports.waiting, 0)
    assert.equal((await box.take(REPORT, '192.0.2.200')).status, 200, 'the next one goes on')
  } finally {
    AbortSignal.timeout = real
  }
})

test('a report that got into its thread counts, though its headline was not changed', async () => {
  const box = desk()
  assert.equal((await box.take()).status, 200)
  box.fail = (path, method) => (method === 'PATCH' ? new Response('', { status: 500 }) : null)
  const said = []
  for (let i = 0; i < 6; i++) said.push((await box.take()).status)
  assert.deepEqual(said, [200, 200, 200, 429, 429, 429])
  assert.equal(box.sql.exec('SELECT SUM(reports) AS n FROM sent').toArray()[0].n, 4)
})

test('an address is forgotten after an hour, though nobody sends any more', async () => {
  const box = desk()
  await box.take()
  assert.equal(box.reports.senders.by.size, 1)
  box.reports.forget(box.at + 3_599_999)
  assert.equal(box.reports.senders.by.size, 1)
  box.reports.forget(box.at + 3_600_000)
  assert.equal(box.reports.senders.by.size, 0)
})

test('a text is never cut through a character', () => {
  for (let before = 80; before < 95; before++) {
    const { title } = readReport(JSON.stringify({ ...REPORT, title: `${'a'.repeat(before)}${'😀'.repeat(20)}` }))
    assert.ok(title.isWellFormed() && title.length <= 90, title)
  }
  assert.ok(readReport(`{"v":"2.2.0","bug":"abc","title":"half \\ud83d"}`).title.isWellFormed())
})

test('a report Discord did not take counts for nobody', async () => {
  const box = desk()
  box.fail = () => new Response('', { status: 503 })
  for (let i = 0; i < 6; i++) assert.equal((await box.take()).status, 503)
  assert.equal(box.sql.exec('SELECT COUNT(*) AS n FROM sent').toArray()[0].n, 0, 'the day keeps its room')
  // Discord is back: the same address still has its four.
  box.fail = () => null
  for (let i = 0; i < 4; i++) assert.equal((await box.take()).status, 200)
  assert.equal((await box.take()).status, 429)
  assert.equal(box.sql.exec('SELECT SUM(reports) AS n FROM sent').toArray()[0].n, 4)
})

test('an address that keeps trying while Discord is away is stopped', async () => {
  const box = desk()
  box.fail = () => new Response('', { status: 503 })
  const said = []
  for (let i = 0; i < 14; i++) said.push((await box.take()).status)
  assert.deepEqual(said, [...Array(12).fill(503), 429, 429])
  assert.equal((await box.take(REPORT, '192.0.2.8')).status, 503, 'another address may')
  box.at += 3_600_000
  box.fail = () => null
  assert.equal((await box.take()).status, 200, 'an hour later')
})

test('reports sent all at once are not more than four either', async () => {
  const box = desk()
  const said = await Promise.all(Array.from({ length: 7 }, () => box.take()))
  assert.deepEqual(said.map(one => one.status).sort(), [200, 200, 200, 200, 429, 429, 429])
})

test('without a channel or a token none is taken', async () => {
  for (const env of [{ ...ENV, CHANNEL_REPORTS: '' }, { ...ENV, DISCORD_BOT_TOKEN: undefined }]) {
    const box = desk(env)
    assert.deepEqual(await box.take(), { status: 503 })
    assert.equal(box.sent.length, 0)
  }
})

test('the door reads a report at its own path and size', async () => {
  const passed = []
  const env = {
    COUNTS: {
      idFromName: n => n,
      get: () => ({ fetch: async (url, init) => (passed.push([url, JSON.parse(init.body).bug]), Response.json({ number: 1 })) }),
    },
  }
  const ask = (path, body) => worker.fetch(new Request(`https://relay${path}`, { method: 'POST', body }), env).then(r => r.status)
  assert.equal(await ask('/v1/report', JSON.stringify(REPORT)), 200)
  assert.equal(await ask('/v1/report', '{"v":"2.2.0"}'), 400)
  assert.equal(await ask('/v1/play', JSON.stringify({ ...REPORT, log: 'x'.repeat(200) })), 413, 'too long for a count')
  assert.deepEqual(passed, [['https://counts/report', REPORT.bug]])
})

test('the reports are read back from Discord, the new ones alone, with their files', async () => {
  const box = desk()
  await box.take()
  box.at += 60_000
  await box.take({ ...REPORT, bug: 'crash:other', title: 'Crash elsewhere' })
  const at = n => new Date(Date.UTC(2026, 11, 22, 11, n)).toISOString()
  const asked = []
  box.reports.send = async (url, init) => {
    asked.push([init.method, url])
    if (url.startsWith('https://cdn.discordapp.com/')) {
      assert.equal(init.headers.authorization, undefined, 'the token goes to the API alone')
      return new Response('the log')
    }
    assert.equal(init.headers.authorization, 'Bot secret-token')
    return Response.json([
      { timestamp: at(1), content: '**#2**', attachments: [{ url: 'https://cdn.discordapp.com/a/report-2.txt' }] },
      { timestamp: at(1), content: 'a person', attachments: [{ url: 'https://example.org/x.txt' }] },
      { timestamp: at(-5), content: 'old', attachments: [] },
    ])
  }
  const all = await box.reports.read(0)
  assert.equal(all.status, 200)
  assert.deepEqual(all.body.bugs.map(b => b.title), ['Crash elsewhere', 'Crash in nvwgf2umx.dll'])
  const since = Date.UTC(2026, 11, 22, 11, 0, 30) / 1000
  asked.length = 0
  const { body } = await box.reports.read(since)
  assert.equal(body.bugs.length, 1)
  assert.deepEqual(body.bugs[0].entries.map(e => [e.text, e.log]), [['**#2**', 'the log'], ['a person', '']])
  assert.ok(asked.every(([method, url]) => method === 'GET' && !url.includes('example.org')))
  box.reports.send = async () => new Response(null, { status: 403 })
  const log = console.error
  console.error = () => {}
  assert.deepEqual(await box.reports.read(0), { status: 503 })
  console.error = log
})

test('nobody reads the reports without the key, and without a key there is nothing to read', async () => {
  const key = 'k'.repeat(48)
  let reached = 0
  const env = READ_KEY => ({
    READ_KEY,
    COUNTS: { idFromName: () => 'all', get: () => ({ fetch: async url => (reached++, Response.json({ url })) }) },
  })
  const ask = (setting, authorization, query = '', method = 'GET') =>
    worker.fetch(new Request(`https://relay/v1/reports${query}`, { method, headers: authorization ? { authorization } : {} }), env(setting))
  for (const [setting, given] of [[undefined, 'Bearer undefined'], ['', 'Bearer '], ['short', 'Bearer short'], [key, ''], [key, key], [key, `Bearer ${key}x`], [key, `Bearer ${key.slice(1)}`]])
    assert.equal((await ask(setting, given)).status, 404, `${setting} ${given}`)
  assert.equal(reached, 0)
  assert.equal((await ask(key, `Bearer ${key}`, '', 'POST')).status, 400)
  assert.equal((await ask(key, `Bearer ${key}`, '', 'PUT')).status, 405)
  assert.equal((await ask(key, `Bearer ${key}`, '?since=-1')).status, 400)
  assert.equal((await ask(key, `Bearer ${key}`, '?since=x')).status, 400)
  const read = await ask(key, `Bearer ${key}`, '?since=1782000000')
  assert.deepEqual([read.status, await read.json()], [200, { url: 'https://counts/read?since=1782000000' }])
})

test('an answer goes through the same door as the mark: with the key alone, words of a sane length', async () => {
  const key = 'k'.repeat(40)
  const passed = []
  const env = { READ_KEY: key, COUNTS: { idFromName: name => name, get: () => ({ fetch: async (url, init) => (passed.push([url, init.method, JSON.parse(init.body)]), Response.json({})) }) } }
  const ask = (body, authorization = `Bearer ${key}`) =>
    worker.fetch(new Request('https://relay/v1/reports', { method: 'POST', headers: { authorization }, body: JSON.stringify(body) }), env)
  assert.equal((await ask({ done: 'manual-13', say: 'Fixed.' }, 'Bearer wrong')).status, 404)
  for (const body of [null, {}, { say: 'x' }, { done: 13 }, { done: 'x'.repeat(81) }, { done: 'manual-13', say: 5 }, { done: 'manual-13', say: 'x'.repeat(1501) }])
    assert.equal((await ask(body)).status, 400, JSON.stringify(body))
  assert.deepEqual(passed, [])
  assert.equal((await ask({ done: 'manual-13', say: '  Fixed. ' })).status, 200)
  assert.equal((await ask({ done: 'manual-13' })).status, 200)
  assert.deepEqual(passed, [
    ['https://counts/done', 'POST', { bug: 'manual-13', say: 'Fixed.' }],
    ['https://counts/done', 'POST', { bug: 'manual-13', say: '' }],
  ])
})

test('a bug that is settled is told so in its thread, then marked; the answer is not read back as a report', async () => {
  const box = desk()
  const asked = []
  let refused = false
  const send = box.send
  box.reports.send = async (url, init) => {
    const path = url.replace('https://discord.com/api/v10/channels/', '')
    if (path.includes('/reactions/')) return asked.push([init.method, path.split('/').at(-3)]), new Response(null, { status: 204 })
    if (init.method === 'POST' && typeof init.body === 'string' && init.body.includes(ANSWER)) {
      asked.push([init.method, path, JSON.parse(init.body)])
      return new Response('{}', { status: refused ? 403 : 200 })
    }
    return send(url, init)
  }
  assert.deepEqual(await box.take(), { status: 200, number: 1 })
  assert.deepEqual(await box.reports.done('no:such-bug', 'Fixed.'), { status: 404 })
  assert.deepEqual(asked, [])
  assert.deepEqual(await box.reports.done(REPORT.bug, 'Fixed in the next version. @everyone'), { status: 200 })
  assert.deepEqual(asked.map(([method]) => method), ['POST', 'PUT'], 'the words before the mark')
  assert.match(asked[0][1], /^\d+\/messages$/)
  assert.deepEqual(asked[0][2], { content: `${ANSWER}\nFixed in the next version. @everyone`, allowed_mentions: { parse: [] } })
  // Not said: not marked either.
  asked.length = 0
  refused = true
  assert.deepEqual(await box.reports.done(REPORT.bug, 'Fixed.'), { status: 503 })
  assert.deepEqual(asked.map(([method]) => method), ['POST'])
  // Read back: the player's words alone.
  const at = new Date(box.reports.now()).toISOString()
  box.reports.send = async () => Response.json([{ timestamp: at, content: `${ANSWER}\nFixed.` }, { timestamp: at, content: '**#1** · 2.2.1' }])
  const { body } = await box.reports.read(0)
  assert.deepEqual(body.bugs[0].entries.map(entry => entry.text), ['**#1** · 2.2.1'])
})

const PLAYERS = '1'.repeat(19)
/** A desk with the channel for the players too: `posts` has what each channel and thread got, the marks included. */
function openDesk() {
  const box = desk()
  box.reports.env = { ...ENV, CHANNEL_ANSWERS: PLAYERS }
  const posts = []
  const files = new Map()
  box.reports.send = async (url, init) => {
    if (files.has(url)) return new Response(files.get(url))
    const path = url.replace('https://discord.com/api/v10/channels/', '')
    if (box.refuse?.(path, init.method)) return new Response('{}', { status: 403 })
    if (init.method === 'GET') {
      const from = path.split('/')[0]
      const there = posts.filter(p => p.path === `${from}/messages` && p.method === 'POST')
      return Response.json(there.map(p => ({ timestamp: new Date(box.at).toISOString(), content: p.content, attachments: p.file ? [p.file] : [] })).reverse())
    }
    if (path.includes('/reactions/')) return posts.push({ path: path.replace(/reactions.*/, 'mark'), method: init.method }), new Response(null, { status: 204 })
    const form = init.body instanceof FormData
    const said = init.body && JSON.parse(form ? init.body.get('payload_json') : init.body)
    if (said && !said.name) assert.deepEqual(said.allowed_mentions, { parse: [] })
    const blob = form && init.body.get('files[0]')
    let file
    if (blob) {
      file = { url: `https://cdn.discordapp.com/${files.size}`, filename: blob.name }
      files.set(file.url, await blob.text())
    }
    posts.push({ path, method: init.method, content: said?.content, name: said?.name, file, log: file && files.get(file.url) })
    return Response.json({ id: String(300000000000000000n + BigInt(posts.length)) })
  }
  const [team, open] = [box.reports.env.CHANNEL_REPORTS, PLAYERS]
  /** What a channel got, with its threads: the same words for both, whatever the numbers of the messages. */
  const of = channel => {
    const own = posts.filter(p => p.path.startsWith(`${channel}/`))
    const threads = own.filter(p => p.path.endsWith('/threads')).map(p => p.path.split('/')[2])
    return posts
      .filter(p => p.path.startsWith(`${channel}/`) || threads.includes(p.path.split('/')[0]))
      .map(({ path, method, content, name, log }) => ({ method, kind: path.split('/').at(-1).replace(/^\d+$/, 'message'), content, name, log }))
  }
  return { box, posts, team: () => of(team), open: () => of(open) }
}

test('players have the same channel: the report, its log, its thread, our answer and the marks', async () => {
  const { box, team, open } = openDesk()
  assert.equal((await box.take({ ...REPORT, v: '2.2.1', bug: 'manual', title: 'x', said: 'the road is blurred', reply: 'someone' })).number, 1)
  assert.deepEqual(open(), team())
  assert.equal(open().length, 3)
  assert.ok(open()[2].content.includes('the road is blurred') && open()[2].log === REPORT.log)
  assert.deepEqual(await box.reports.done('manual-1', 'Fixed in 2.2.2.'), { status: 200 })
  assert.deepEqual(open(), team())
  assert.equal(open()[3].content, `${ANSWER}\nFixed in 2.2.2.`)
  // A crash reported again: its message says so, and the mark goes.
  await box.take()
  await box.reports.done(REPORT.bug)
  await box.take()
  assert.deepEqual(open(), team())
  assert.ok(open().some(p => p.method === 'DELETE' && p.kind === 'mark'))
})

test('a channel for the players that takes nothing is no failure of the report', async () => {
  const { box, team, open } = openDesk()
  // Threads refused: no message without one stays there.
  box.refuse = (path, method) => method === 'POST' && path.startsWith(PLAYERS) && path.endsWith('/threads')
  assert.equal((await box.take()).status, 200)
  assert.deepEqual(open().map(p => p.method), ['POST', 'DELETE'])
  assert.deepEqual(await box.reports.done(REPORT.bug, 'Fixed.'), { status: 200 })
  assert.equal(team().at(-1).kind, 'mark')
  // Allowed since: the next report opens it.
  box.refuse = undefined
  assert.equal((await box.take()).status, 200)
  assert.ok(open().at(-1).content.startsWith('**#2**'))
})

test('a bug of before is copied once, with its log and its answer', async () => {
  const { box, team, open } = openDesk()
  delete box.reports.env.CHANNEL_ANSWERS
  await box.take({ ...REPORT, bug: 'manual', title: 'x', said: 'words' })
  await box.reports.done('manual-1', 'Fixed.')
  assert.deepEqual(await box.reports.copy('manual-1'), { status: 503 })
  box.reports.env.CHANNEL_ANSWERS = PLAYERS
  assert.deepEqual(await box.reports.copy('manual-9'), { status: 404 })
  // Refused halfway: nothing of it is kept as done.
  box.refuse = (path, method) => method === 'POST' && !path.startsWith(PLAYERS)
  assert.deepEqual(await box.reports.copy('manual-1'), { status: 503 })
  box.refuse = undefined
  const before = open().length
  assert.deepEqual(await box.reports.copy('manual-1'), { status: 200 })
  const copied = open().slice(before)
  assert.deepEqual(copied, team())
  assert.deepEqual(await box.reports.copy('manual-1'), { status: 200 })
  assert.equal(open().length, before + copied.length)
})

test('the name of an account that is still in a log is not shown to everybody', () => {
  assert.equal(
    withoutNames('at C:\\Users\\Jane Doe\\x.dll\n"d:/users/jdoe/y" /home/kim/z\nhello jane doe, JDOE and kim; jdoes'),
    'at C:\\Users\\<user>\\x.dll\n"d:/users/<user>/y" /home/<user>/z\nhello <user>, <user> and <user>; jdoes',
  )
  const kept = 'C:\\Users\\Public\\a C:\\Users\\<user>\\b the public user in game /home/deck/c'
  assert.equal(withoutNames(kept), kept)
  assert.equal(withoutNames('write to a.b@mail.example please'), 'write to <address> please')
})

test('a bug looked into has its mark, which goes when it is reported again', async () => {
  const box = desk()
  const asked = []
  const send = box.send
  box.reports.send = async (url, init) => {
    const path = url.replace('https://discord.com/api/v10/channels/', '')
    if (!path.includes('/reactions/')) return send(url, init)
    assert.equal(init.headers.authorization, 'Bot secret-token')
    asked.push([init.method, path])
    return new Response(null, { status: 204 })
  }
  assert.deepEqual(await box.take(), { status: 200, number: 1 })
  assert.deepEqual(asked, [], 'a first report has nothing to take away')
  assert.deepEqual(await box.reports.done('no:such-bug'), { status: 404 })
  assert.deepEqual(await box.reports.done(REPORT.bug), { status: 200 })
  assert.equal(asked.length, 1)
  assert.match(asked[0][1], new RegExp(`^${CHANNEL}/messages/\\d+/reactions/%E2%9C%85/@me$`))
  assert.equal(asked[0][0], 'PUT')
  assert.deepEqual(await box.take(), { status: 200, number: 2 })
  assert.deepEqual(asked[1], ['DELETE', asked[0][1]])
  box.reports.send = async (url, init) => {
    if (url.includes('/reactions/')) throw new TypeError('no route')
    return send(url, init)
  }
  assert.deepEqual(await box.take(), { status: 200, number: 3 }, 'a mark that stays does not lose the report')
})
