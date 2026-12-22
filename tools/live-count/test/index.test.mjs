// node --test tools/live-count/test/index.test.mjs   (needs Node 22.5+ for node:sqlite; no account, no network)
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker, { Counts, dayOf, message, readPlay } from '../src/index.js'

const HOOK = 'https://discord.com/api/webhooks/1/secret-token'
const START = Date.UTC(2026, 11, 22, 11, 0, 0)

function relay(env = { DISCORD_WEBHOOK: HOOK }) {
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
      box.sent.push({ url, method: init.method, body: JSON.parse(init.body) })
      return box.discord(url, init)
    }
    return counts
  }
  const box = {
    at: START,
    sent: [],
    discord: async (_url, init) => (init.method === 'POST' ? Response.json({ id: '77' }) : Response.json({})),
    counts: null,
    sleep: () => void (box.counts = wake()),
    alarmAt: () => alarm,
    async ring() {
      box.at = Math.max(box.at, alarm)
      alarm = null
      await box.counts.alarm()
    },
    async play(v, last = null, from = '192.0.2.1') {
      const response = await box.counts.fetch(
        new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: v, last, from }) }),
      )
      return { status: response.status, body: response.status === 200 ? await response.json() : null }
    },
    text: () => box.sent.at(-1).body.embeds[0].description,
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
  await box.ring()
  assert.equal(box.text(), "En jeu maintenant : **3**\nJoueurs aujourd'hui : **3**\n\n2.2.0 : 2 (67 %)\n2.2.1 : 1 (33 %)")
  // Ten minutes later one of them still plays: nobody is counted twice.
  box.at = START + 10 * 60_000
  await box.play('2.2.0', first.body.day)
  await box.ring()
  assert.match(box.text(), /^En jeu maintenant : \*\*1\*\*\nJoueurs aujourd'hui : \*\*3\*\*/)
})

test('the counts outlive the object, and its message is edited, never posted twice', async () => {
  const box = relay()
  await box.play('2.2.0')
  await box.ring()
  box.sleep()
  await box.ring()
  assert.deepEqual(
    box.sent.map(s => [s.method, s.url]),
    [
      ['POST', `${HOOK}?wait=true`],
      ['PATCH', `${HOOK}/messages/77`],
    ],
  )
  assert.match(box.text(), /En jeu maintenant : \*\*1\*\*/)
  // The last word is 0, then the relay rests.
  while (box.alarmAt() !== null) await box.ring()
  assert.match(box.text(), /En jeu maintenant : \*\*0\*\*/)
  assert.ok(box.at - START <= 20 * 60_000)
  await box.play('2.2.0', '2026-12-22')
  assert.notEqual(box.alarmAt(), null)
})

test('a deleted message is posted again', async () => {
  const box = relay()
  await box.play('2.2.0')
  await box.ring()
  box.discord = async (_url, init) =>
    init.method === 'PATCH' ? new Response(null, { status: 404 }) : Response.json({ id: '78' })
  await box.ring()
  box.discord = async () => Response.json({})
  await box.ring()
  assert.equal(box.sent.at(-1).url, `${HOOK}/messages/78`)
})

test('Discord away or asking to wait does not stop the count', async () => {
  const box = relay()
  await box.play('2.2.0')
  box.discord = async () => {
    throw new TypeError(`no route to ${HOOK}`)
  }
  const said = []
  const log = console.error
  console.error = text => said.push(text)
  try {
    await box.ring()
  } finally {
    console.error = log
  }
  assert.deepEqual(said, ['discord: TypeError'])
  assert.equal(box.alarmAt(), box.at + 5 * 60_000)
  box.discord = async () => Response.json({ retry_after: 900 }, { status: 429 })
  await box.ring()
  assert.equal(box.alarmAt(), box.at + 900_000)
})

test('an address that is not a Discord webhook gets nothing', async () => {
  for (const hook of [undefined, 'https://example.com/api/webhooks/1/a', 'https://discord.com.example/api/webhooks/1/a']) {
    const box = relay({ DISCORD_WEBHOOK: hook })
    await box.play('2.2.0')
    const log = console.error
    console.error = () => {}
    await box.ring()
    console.error = log
    assert.equal(box.sent.length, 0)
  }
})

test('one address cannot flood, nor made-up versions fill the table', async () => {
  const box = relay()
  for (let i = 0; i < 30; i++) assert.equal((await box.play(`1.0.${i}`)).status, 200)
  assert.equal((await box.play('2.2.0')).status, 429)
  for (let i = 30; i < 60; i++) await box.play(`1.0.${i}`, null, '192.0.2.9')
  await box.ring()
  assert.match(box.text(), /Joueurs aujourd'hui : \*\*40\*\*/)
  assert.equal(box.text().split('\n').length, 9)
  // The next window starts from nothing.
  box.at = START + 11 * 60_000
  assert.equal((await box.play('2.2.0')).status, 200)
})

test('the message holds plain counts and mentions nobody', () => {
  const none = message({ playing: 0, versions: [] }, START)
  assert.equal(none.embeds[0].description, "En jeu maintenant : **0**\nJoueurs aujourd'hui : **0**")
  assert.deepEqual(none.allowed_mentions, { parse: [] })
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
