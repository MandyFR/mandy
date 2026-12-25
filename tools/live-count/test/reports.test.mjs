// node --test tools/live-count/test/reports.test.mjs   (needs Node 22.13+; no account, no network)
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker from '../src/index.js'
import { Reports, entry, headline, readReport } from '../src/reports.js'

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
  box.reports = new Reports(sql, env, () => box.at, box.send)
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

test('without a channel or a token none is taken', async () => {
  for (const env of [{ ...ENV, CHANNEL_REPORTS: '' }, { ...ENV, DISCORD_BOT_TOKEN: undefined }]) {
    const box = desk(env)
    assert.deepEqual(await box.take(), { status: 503 })
    assert.equal(box.sent.length, 0)
  }
})

test('a report Discord refuses or cannot reach does not use up its sender hour', async () => {
  const box = desk()
  const log = console.error
  const said = []
  console.error = text => said.push(text)
  try {
    box.fail = () => new Response(null, { status: 500 })
    for (let i = 0; i < 6; i++) assert.deepEqual(await box.take(), { status: 503 })
    box.fail = () => {
      throw new TypeError('no route')
    }
    for (let i = 0; i < 6; i++) await assert.rejects(box.take(), TypeError)
  } finally {
    console.error = log
  }
  assert.equal(said.length, 6)
  box.fail = () => null
  for (let number = 1; number <= 4; number++) assert.deepEqual(await box.take(), { status: 200, number })
  assert.deepEqual(await box.take(), { status: 429 })
})

test('an address with no channel to send to keeps its four places until it has one', async () => {
  const env = { ...ENV, CHANNEL_REPORTS: '' }
  const box = desk(env)
  for (let i = 0; i < 6; i++) assert.deepEqual(await box.take(), { status: 503 })
  env.CHANNEL_REPORTS = CHANNEL
  for (let number = 1; number <= 4; number++) assert.deepEqual(await box.take(), { status: 200, number })
  assert.deepEqual(await box.take(), { status: 429 })
})

test('refused reports do not count toward the four hundred a day', async () => {
  const box = desk()
  const log = console.error
  let refused = 0
  console.error = () => refused++
  try {
    box.fail = () => new Response(null, { status: 500 })
    for (let i = 0; i < 400; i++) assert.deepEqual(await box.take(REPORT, `198.51.100.${i}`), { status: 503 })
  } finally {
    console.error = log
  }
  assert.equal(refused, 400)
  box.fail = () => null
  // The same addresses may try again, and only the four hundred delivered fill the day.
  for (let i = 0; i < 400; i++) assert.deepEqual(await box.take(REPORT, `198.51.100.${i}`), { status: 200, number: i + 1 })
  assert.deepEqual(await box.take(REPORT, '203.0.113.1'), { status: 429 })
})

test('an address cannot send four more because a shared window happened to reset', async () => {
  const box = desk()
  const start = box.at
  assert.deepEqual(await box.take(REPORT, '192.0.2.2'), { status: 200, number: 1 })
  box.at = start + 3_600_000 - 1
  for (let number = 2; number <= 5; number++) assert.deepEqual(await box.take(), { status: 200, number })
  // Two milliseconds later an hour has passed since the first sender, but not since these four.
  box.at += 2
  assert.deepEqual(await box.take(), { status: 429 })
  assert.deepEqual(await box.take(REPORT, '192.0.2.3'), { status: 200, number: 6 })
  box.at = start + 2 * 3_600_000 - 1
  for (let number = 7; number <= 10; number++) assert.deepEqual(await box.take(), { status: 200, number })
  assert.deepEqual(await box.take(), { status: 429 })
})

test('each report of an address frees its place an hour after it was sent', async () => {
  const box = desk()
  const start = box.at
  for (let number = 1; number <= 4; number++) {
    box.at = start + (number - 1) * 600_000
    assert.deepEqual(await box.take(), { status: 200, number })
  }
  box.at = start + 3_600_000 - 1
  assert.deepEqual(await box.take(), { status: 429 })
  box.at = start + 3_600_000
  assert.deepEqual(await box.take(), { status: 200, number: 5 })
  assert.deepEqual(await box.take(), { status: 429 }, 'only the first place is free')
  box.at = start + 3_600_000 + 600_000 - 1
  assert.deepEqual(await box.take(), { status: 429 })
  box.at = start + 3_600_000 + 600_000
  assert.deepEqual(await box.take(), { status: 200, number: 6 })
  assert.deepEqual(await box.take(), { status: 429 })
})

test('five at once from one address: four held, the fifth refused, and a failed one can be sent again', async () => {
  const box = desk()
  const log = console.error
  const said = []
  console.error = text => said.push(text)
  try {
    let edits = 0
    box.fail = (_path, method) => (method === 'PATCH' && ++edits === 1 ? new Response(null, { status: 429 }) : null)
    const atOnce = await Promise.all(Array.from({ length: 5 }, (_, i) => box.take({ ...REPORT, said: `try ${i + 1}` })))
    assert.deepEqual(atOnce, [{ status: 200, number: 1 }, { status: 503 }, { status: 200, number: 2 }, { status: 200, number: 3 }, { status: 429 }])
  } finally {
    console.error = log
  }
  assert.deepEqual(said, ['discord: 429 for a report'])
  box.fail = () => null
  assert.deepEqual(await box.take({ ...REPORT, said: 'try again' }), { status: 200, number: 4 })
  assert.deepEqual(await box.take({ ...REPORT, said: 'once more' }), { status: 429 })
})

test('queued reports fill the day across an hour boundary, and the one that fails gives its place back', async () => {
  const box = desk()
  box.at = Date.UTC(2026, 11, 22, 12, 59, 58)
  const gate = Promise.withResolvers()
  const send = box.reports.send
  box.reports.send = async (...args) => {
    await gate.promise
    return send(...args)
  }
  let failFirst = true
  box.fail = (path, method) => {
    if (method === 'POST' && path === `${CHANNEL}/messages` && failFirst) {
      failFirst = false
      return new Response(null, { status: 500 })
    }
    return null
  }
  const queued = Array.from({ length: 400 }, (_, i) => box.take(REPORT, `198.51.100.${i}`))
  assert.deepEqual(await box.take(REPORT, '203.0.113.1'), { status: 429 }, 'the four hundredth and first in the same hour')
  box.at += 5_000
  assert.equal(Math.floor(box.at / 3_600_000), Math.floor((box.at - 5_000) / 3_600_000) + 1, 'the clock crossed an hour')
  assert.deepEqual(await box.take(REPORT, '203.0.113.1'), { status: 429 }, 'still full while all four hundred are queued')
  gate.resolve()
  const results = await Promise.all(queued)
  assert.deepEqual(results.slice(1), Array.from({ length: 399 }, (_, i) => ({ status: 200, number: i + 1 })))
  assert.deepEqual(results[0], { status: 503 })
  // The failed report was admitted before the boundary: its place in the day and its sender's hour both come back.
  box.at -= 5_000
  assert.deepEqual(await box.take(REPORT, '198.51.100.0'), { status: 200, number: 400 })
  box.at += 5_000
  assert.deepEqual(await box.take(REPORT, '203.0.113.1'), { status: 429 })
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
  assert.equal(await ask('/v1/play', JSON.stringify({ ...REPORT, log: 'x'.repeat(200) })), 400, 'too long for a count')
  assert.deepEqual(passed, [['https://counts/report', REPORT.bug]])
})
