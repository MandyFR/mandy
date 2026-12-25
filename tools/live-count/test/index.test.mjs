// node --test tools/live-count/test/index.test.mjs   (needs Node 22.5+ for node:sqlite; no account, no network)
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker, { Counts, dayOf, names, readPlay } from '../src/index.js'

const ENV = {
  DISCORD_BOT_TOKEN: 'secret-token',
  CHANNEL_PLAYING: '100000000000000001',
  CHANNEL_TODAY: '100000000000000002',
  CHANNEL_VERSION: '100000000000000003',
  CHANNEL_OTHERS: '100000000000000004',
}
const START = Date.UTC(2026, 11, 22, 11, 0, 0)

function relay(env = ENV) {
  const db = new DatabaseSync(':memory:')
  let alarm = null
  const storage = {
    sql: {
      exec(query, ...values) {
        const statement = db.prepare(query)
        const rows = /^SELECT/.test(query) ? statement.all(...values) : (statement.run(...values), [])
        return { toArray: () => rows }
      },
    },
    getAlarm: async () => alarm,
    setAlarm: async at => void (alarm = at),
  }
  const wake = () => {
    const counts = new Counts({ storage }, env)
    counts.now = () => box.at
    counts.send = async (url, init) => {
      const response = await box.discord(url, init)
      box.sent.push({ url, ...init })
      if (response.ok) box.shown[url.slice(-1)] = JSON.parse(init.body).name
      return response
    }
    return counts
  }
  const box = {
    at: START,
    sent: [],
    shown: {},
    discord: async () => Response.json({}),
    counts: null,
    sleep: () => void (box.counts = wake()),
    alarmAt: () => alarm,
    async ring() {
      box.at = Math.max(box.at, alarm)
      alarm = null
      const said = []
      const log = console.error
      console.error = text => said.push(text)
      try {
        await box.counts.alarm()
      } finally {
        console.error = log
      }
      return said
    },
    async play(v, last = null, from = '192.0.2.1') {
      const response = await box.counts.fetch(
        new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: v, last, from }) }),
      )
      return { status: response.status, body: response.status === 200 ? await response.json() : null }
    },
  }
  box.sleep()
  return box
}

test('only a version and a day are read', () => {
  assert.deepEqual(readPlay('{"v":"2.2.0"}'), { version: '2.2.0', last: null })
  assert.deepEqual(readPlay('{"v":"2.2.0","last":"2026-12-21","gpu":"x"}'), { version: '2.2.0', last: '2026-12-21' })
  for (const bad of ['', '[]', 'null', '{}', '{"v":2}', '{"v":"@everyone"}', '{"v":"2.2.0\\n**x**"}', '{"v":"2.2.0","last":"x"}'])
    assert.equal(readPlay(bad), null, bad)
  assert.equal(readPlay(`{"v":"2.2.0","x":"${'a'.repeat(200)}"}`), null)
})

test('a day begins at midnight in Paris', () => {
  assert.equal(dayOf(Date.UTC(2026, 11, 22, 22, 59), 'Europe/Paris'), '2026-12-22')
  assert.equal(dayOf(Date.UTC(2026, 11, 22, 23, 0), 'Europe/Paris'), '2026-12-23')
})

test('a player counts once a day and plays while messages come', async () => {
  const box = relay()
  const first = await box.play('2.2.0')
  assert.deepEqual(first, { status: 200, body: { day: '2026-12-22' } })
  await box.play('2.2.0', null, '192.0.2.2')
  await box.play('2.2.1', '2026-12-21', '192.0.2.3')
  assert.deepEqual(await box.ring(), [])
  assert.deepEqual(box.shown, { 1: 'Playing now: 3', 2: 'Players today: 3', 3: '2.2.0: 67%', 4: 'Other versions: 33%' })
  // Ten minutes later one of them still plays: nobody is counted twice, and only the name that changed is sent.
  box.at = START + 10 * 60_000
  await box.play('2.2.0', first.body.day)
  box.sent.length = 0
  await box.ring()
  assert.deepEqual(box.shown, { 1: 'Playing now: 1', 2: 'Players today: 3', 3: '2.2.0: 67%', 4: 'Other versions: 33%' })
  assert.equal(box.sent.length, 1)
  assert.equal(box.sent[0].url, 'https://discord.com/api/v10/channels/100000000000000001')
  assert.equal(box.sent[0].method, 'PATCH')
  assert.equal(box.sent[0].headers.authorization, 'Bot secret-token')
  assert.deepEqual(JSON.parse(box.sent[0].body), { name: 'Playing now: 1' })
})

test('the counts and the names outlive the object, which rests on 0', async () => {
  const box = relay()
  await box.play('2.2.0')
  await box.ring()
  box.sleep()
  await box.play('2.2.0', '2026-12-22')
  while (box.alarmAt() !== null) await box.ring()
  assert.equal(box.shown[1], 'Playing now: 0')
  assert.equal(box.shown[2], 'Players today: 1')
  assert.ok(box.at - START <= 21 * 60_000)
  await box.play('2.2.0', '2026-12-22')
  assert.notEqual(box.alarmAt(), null)
})

test('a channel is renamed at most once in ten minutes', async () => {
  const box = relay()
  const at = []
  box.discord = async url => (url.endsWith('1') && at.push(box.at), Response.json({}))
  for (let minute = 0; minute < 120; minute++) {
    box.at = START + minute * 60_000
    for (let i = 0; i <= minute % 7; i++) await box.play('2.2.0', '2026-12-22', `192.0.2.${i}`)
    if (box.alarmAt() <= box.at) await box.ring()
  }
  assert.ok(at.length > 5)
  for (let i = 1; i < at.length; i++) assert.ok(at[i] - at[i - 1] >= 10 * 60_000)
})

test('Discord away, refusing or asking to wait does not stop the count', async () => {
  const box = relay()
  await box.play('2.2.0')
  box.discord = async () => {
    throw new TypeError('no route, Bot secret-token')
  }
  assert.deepEqual(await box.ring(), ['discord: TypeError'])
  assert.equal(box.alarmAt(), box.at + 10 * 60_000)
  await box.play('2.2.0', '2026-12-22')
  box.discord = async () => Response.json({ retry_after: 900 }, { status: 429 })
  assert.deepEqual(await box.ring(), [])
  assert.equal(box.alarmAt(), box.at + 900_000)
  await box.play('2.2.0', '2026-12-22')
  box.discord = async url => (url.endsWith('1') ? new Response(null, { status: 403 }) : Response.json({}))
  assert.deepEqual(await box.ring(), ['discord: 403 for PLAYING'])
  assert.equal(box.shown[2], 'Players today: 1')
  // The last 0 is said again until Discord takes it, then the relay rests.
  box.discord = async () => new Response(null, { status: 500 })
  for (let i = 0; i < 4; i++) await box.ring()
  assert.equal(box.shown[1], undefined)
  box.discord = async () => Response.json({})
  await box.ring()
  assert.equal(box.shown[1], 'Playing now: 0')
  assert.equal(box.alarmAt(), null)
})

test('without a token, or with something else than a channel, nothing is sent', async () => {
  for (const env of [{ ...ENV, DISCORD_BOT_TOKEN: undefined }, { DISCORD_BOT_TOKEN: 'x', CHANNEL_PLAYING: '../users/@me' }]) {
    const box = relay(env)
    await box.play('2.2.0')
    await box.ring()
    assert.equal(box.sent.length, 0)
  }
})

test('one address cannot flood, nor made-up versions fill the table', async () => {
  const box = relay()
  for (let i = 0; i < 30; i++) assert.equal((await box.play(`1.0.${i}`)).status, 200)
  assert.equal((await box.play('2.2.0')).status, 429)
  for (let i = 30; i < 60; i++) await box.play(`1.0.${i}`, null, '192.0.2.9')
  await box.ring()
  assert.equal(box.shown[2], 'Players today: 40')
  // The next window starts from nothing.
  box.at = START + 11 * 60_000
  assert.equal((await box.play('2.2.0')).status, 200)
})

test('one address slides its own ten-minute window', async () => {
  const box = relay()
  const ip = '192.0.2.1'
  for (let i = 0; i < 30; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200, `t0 play ${i}`)
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
  box.at = START + 599_999
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
  box.at = START + 600_000
  for (let i = 0; i < 30; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200, `t0+10m play ${i}`)
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
  box.at = START + 1_200_000
  assert.equal((await box.play('2.2.0', null, ip)).status, 200)
})

test('an address cannot double its allowance across a ten-minute boundary', async () => {
  const box = relay()
  const ip = '192.0.2.1'
  // Thirty plays in the first thirty milliseconds of the window.
  for (let i = 1; i <= 30; i++) {
    box.at = START + i
    assert.equal((await box.play('2.2.0', null, ip)).status, 200, `first play ${i}`)
  }
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
  // Ten minutes after the first play, only that one timestamp has expired: a thirty-play burst gets one slot.
  box.at = START + 600_001
  let burst = 0
  for (let i = 0; i < 30; i++) if ((await box.play('2.2.0', null, ip)).status === 200) burst++
  assert.equal(burst, 1)
  // The other twenty-nine expire one by one, not all at once.
  box.at = START + 600_031
  for (let i = 0; i < 29; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200, `late play ${i}`)
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
})

test('plays spread over ten minutes never double the allowance', async () => {
  const box = relay()
  const ip = '192.0.2.7'
  for (let i = 0; i < 15; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200)
  box.at = START + 5 * 60_000
  for (let i = 0; i < 15; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200)
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
  box.at = START + 10 * 60_000
  for (let i = 0; i < 15; i++) assert.equal((await box.play('2.2.0', null, ip)).status, 200)
  assert.equal((await box.play('2.2.0', null, ip)).status, 429)
})

test('the global twenty thousand roll also slides across addresses', () => {
  const box = relay()
  const t0 = START
  let accepted = 0
  for (let i = 0; i < 10_000; i++) if (box.counts.allowed(`sender-${i}`, t0)) accepted++
  for (let i = 10_000; i < 20_000; i++) if (box.counts.allowed(`sender-${i}`, t0 + 300_000)) accepted++
  assert.equal(accepted, 20_000)
  assert.equal(box.counts.allowed('sender-late', t0 + 599_999), false)
  // The first ten thousand expire at t0+600_000; the second ten thousand still hold their slots.
  let next = 0
  for (let i = 20_000; i < 30_000; i++) if (box.counts.allowed(`sender-${i}`, t0 + 600_000)) next++
  assert.equal(next, 10_000)
  assert.equal(box.counts.allowed('sender-late', t0 + 600_000), false)
  assert.equal(box.counts.allowed('sender-late', t0 + 900_001), true)
})

test('the names are plain counts', () => {
  assert.deepEqual(names({ playing: 0, versions: [] }), { PLAYING: 'Playing now: 0', TODAY: 'Players today: 0' })
  assert.deepEqual(names({ playing: 1234, versions: [{ version: '2.2.0', players: 5678 }] }), {
    PLAYING: 'Playing now: 1,234',
    TODAY: 'Players today: 5,678',
    VERSION: '2.2.0: 100%',
    OTHERS: 'Other versions: 0%',
  })
})

test('the door takes one path, one method and small bodies', async () => {
  const passed = []
  const env = {
    COUNTS: { idFromName: n => n, get: () => ({ fetch: async (_u, init) => (passed.push(JSON.parse(init.body)), Response.json({})) }) },
  }
  const ask = (path, init) => worker.fetch(new Request(`https://relay${path}`, init), env).then(r => r.status)
  const headers = { 'cf-connecting-ip': '192.0.2.1' }
  assert.equal(await ask('/', {}), 404)
  assert.equal(await ask('/v1/play', {}), 405)
  assert.equal(await ask('/v1/play', { method: 'POST', body: 'x' }), 400)
  assert.equal(await ask('/v1/play', { method: 'POST', body: 'x'.repeat(5000) }), 400)
  assert.equal(await ask('/v1/play', { method: 'POST', body: '{"v":"2.2.0"}', headers }), 200)
  assert.deepEqual(passed, [{ version: '2.2.0', last: null, from: '192.0.2.1' }])
})
