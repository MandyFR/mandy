// node --test tools/live-count/test/index.test.mjs   (needs Node 22.5+ for node:sqlite; no account, no network)
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker, { channels, Counts, dayOf, names, readPlay, readRefused, readStop, householdOf } from '../src/index.js'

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
    async play(v, last = null, from = '192.0.2.1', minutes) {
      const response = await box.counts.fetch(
        new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: v, last, minutes, from }) }),
      )
      return { status: response.status, body: response.status === 200 ? await response.json() : null }
    },
    async stop(stop, minutes = 60, from = '192.0.2.1') {
      const response = await box.counts.fetch(new Request('https://counts/stop', { method: 'POST', body: JSON.stringify({ stop, minutes, from }) }))
      return response.status
    },
    async refuse(refused, from = '192.0.2.1') {
      const response = await box.counts.fetch(new Request('https://counts/refused', { method: 'POST', body: JSON.stringify({ refused, from }) }))
      return { status: response.status, body: response.status === 200 ? await response.json() : null }
    },
    counted: async () => (await box.counts.fetch(new Request('https://counts/counted'))).json(),
  }
  box.sleep()
  return box
}

test('only a version and a day are read', () => {
  assert.deepEqual(readPlay('{"v":"2.2.0"}'), { version: '2.2.0', last: null, minutes: 10 })
  assert.deepEqual(readPlay('{"v":"2.2.0","last":"2026-12-21","gpu":"x"}'), { version: '2.2.0', last: '2026-12-21', minutes: 10 })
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
  assert.deepEqual(first, { status: 200, body: { day: '2026-12-22', every: 60 } })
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

test('players who keep playing are counted all the time, once each, but for one or two in forty', async () => {
  const box = relay()
  // Forty games, begun one after the other, each saying so every ten minutes and up to five seconds late.
  const games = Array.from({ length: 40 }, (_, i) => ({ next: START + i * 14_300, late: (i * 1_300) % 5_000, from: `192.0.2.${i}` }))
  const seen = []
  for (let at = START; at < START + 60 * 60_000; at += 1_000) {
    box.at = at
    for (const game of games) {
      if (at < game.next) continue
      await box.play('2.2.0', '2026-12-22', game.from)
      game.next = at + 10 * 60_000 + game.late
    }
    if (at >= START + 15 * 60_000) seen.push(box.counts.numbers(at).playing)
  }
  assert.ok(Math.min(...seen) >= 39, `${Math.min(...seen)} at the least`)
  assert.ok(Math.max(...seen) <= 42, `${Math.max(...seen)} at the most`)
  // They stop: none is left eleven minutes later.
  assert.equal(box.counts.numbers(box.at + 11 * 60_000).playing, 0)
})

test('a launcher that sends every half hour counts as long, among those that send every ten minutes', async () => {
  const box = relay()
  const games = Array.from({ length: 40 }, (_, i) => ({ next: START + i * 44_300, late: (i * 1_300) % 5_000, from: `192.0.2.${i}`, every: i % 4 ? 30 : undefined }))
  const seen = []
  let sent = 0
  for (let at = START; at < START + 120 * 60_000; at += 1_000) {
    box.at = at
    for (const game of games) {
      if (at < game.next) continue
      const response = await box.play('2.2.8', '2026-12-22', game.from, game.every)
      assert.equal(response.body.every, 60)
      game.next = at + (game.every ?? 10) * 60_000 + game.late
      sent += 1
    }
    if (at >= START + 35 * 60_000) seen.push(box.counts.numbers(at).playing)
  }
  assert.ok(Math.min(...seen) >= 39, `${Math.min(...seen)} at the least`)
  assert.ok(Math.max(...seen) <= 43, `${Math.max(...seen)} at the most`)
  assert.ok(sent < 260, `${sent} messages, 480 by every ten minutes`)
  assert.equal(box.counts.numbers(box.at + 31 * 60_000).playing, 0, 'they stop')
  // The day's players are not counted again in the slots to come.
  assert.equal(box.counts.numbers(START).versions.length, 0)
})

test('a game that ends is not counted any more, one whose PC went off is until its hour is over', async () => {
  const box = relay()
  const playing = () => box.counts.numbers(box.at).playing
  for (const n of [1, 2, 3]) await box.play('2.2.8', null, `192.0.2.${n}`, 60)
  await box.play('2.2.7', null, '192.0.2.4')
  assert.equal(playing(), 4)
  box.at += 21 * 60_000
  // (That of 2.2.7 did not send again.)
  assert.equal(playing(), 3)
  assert.equal(await box.stop(21 * 60), 200)
  assert.equal(playing(), 2, 'at once')
  // Written down and begun again in between: the same.
  await box.ring()
  box.sleep()
  assert.equal(playing(), 2)
  // One goes on, and says so at its hour; the other never says anything again.
  box.at = START + 60 * 60_000 + 3_000
  await box.play('2.2.8', '2026-12-22', '192.0.2.2', 60)
  box.at += 20_000
  assert.equal(playing(), 1)
  box.at = START + 90 * 60_000
  await box.stop(30 * 60 - 3)
  for (const minutes of [0, 31, 120]) assert.equal(box.counts.numbers(box.at + minutes * 60_000).playing, 0, `${minutes} minutes later`)
  assert.equal(box.counts.numbers(box.at).versions[0].players, 3, "the day's players stay")
})

test('made-up stops take the count no lower than none, nor for longer than a message holds', async () => {
  const box = relay()
  for (let n = 0; n < 5; n++) await box.stop(10)
  await box.play('2.2.7')
  assert.equal(box.counts.numbers(box.at).playing, 1)
  box.at += 2 * 60 * 60_000
  await box.play('2.2.8', '2026-12-22', '192.0.2.9', 60)
  assert.equal(box.counts.numbers(box.at).playing, 1)
  for (const bad of ['{}', '{"stop":5}', '{"stop":-1,"for":60}', '{"stop":3600,"for":60}', '{"stop":1.5,"for":60}', '{"stop":5,"for":10}', '{"stop":5,"for":61}', 'x']) assert.equal(readStop(bad), null, bad)
  assert.deepEqual(readStop('{"stop":5,"for":60}'), { stop: 5, minutes: 60 })
})

test('how long a message stands for is ten minutes or a few times that', () => {
  const said = minutes => readPlay(JSON.stringify({ v: '2.2.8', for: minutes }))
  assert.equal(readPlay('{"v":"2.2.7"}').minutes, 10)
  assert.deepEqual([10, 30, 120].map(n => said(n).minutes), [10, 30, 120])
  for (const bad of [0, 5, 25, 130, -30, 30.5, '30', [30]]) assert.equal(said(bad), null, String(bad))
})

test('what was counted by minutes goes on after the change', () => {
  const box = relay()
  const { sql } = box.counts
  sql.exec('INSERT INTO minutes VALUES (?, ?)', START / 60_000 - 3, 7)
  sql.exec('INSERT INTO minutes VALUES (?, ?)', START / 60_000 - 8, 4)
  box.sleep()
  assert.equal(box.counts.numbers(START).playing, 11)
  box.sleep()
  assert.equal(box.counts.numbers(START).playing, 11, 'and once only')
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

test('several channels, of several servers, all say a count', async () => {
  assert.deepEqual(channels(' 100000000000000001, 200000000000000001,,../users/@me '), ['100000000000000001', '200000000000000001'])
  assert.deepEqual(channels(undefined), [])
  const box = relay({ ...ENV, CHANNEL_PLAYING: '100000000000000001,200000000000000001' })
  // One server that refuses the bot does not keep the other from saying it.
  box.discord = async url => (url.endsWith('/100000000000000001') ? new Response(null, { status: 403 }) : Response.json({}))
  await box.play('2.2.0')
  assert.deepEqual(await box.ring(), ['discord: 403 for PLAYING'])
  const told = box.sent.filter(({ url }) => /\/[12]00000000000000001$/.test(url)).map(({ body }) => JSON.parse(body).name)
  assert.deepEqual(told, ['Playing now: 1', 'Playing now: 1'])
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
  // Every player counts, and the versions past the most share one row.
  assert.equal(box.shown[2], 'Players today: 60')
  const rows = box.counts.sql.exec('SELECT version, players FROM days').toArray()
  assert.equal(rows.length, 41)
  assert.equal(rows.find(row => row.version === 'other').players, 20)
  // The next window starts from nothing.
  box.at = START + 11 * 60_000
  assert.equal((await box.play('2.2.0')).status, 200)
})

test('a body of no said length is read no further than it may be', async () => {
  let read = 0
  const endless = new ReadableStream({
    pull(controller) {
      read += 64
      controller.enqueue(new Uint8Array(64).fill(97))
    },
  })
  const env = { COUNTS: { idFromName: () => 0, get: () => ({ fetch: () => assert.fail('asked of the object') }) } }
  const request = new Request('https://relay/v1/play', { method: 'POST', body: endless, duplex: 'half' })
  assert.equal((await worker.fetch(request, env)).status, 413)
  assert.ok(read <= 1024, `${read} bytes read`)
})

test('an IPv6 home is one sender', () => {
  const same = ['2001:db8:1:2:3:4:5:6', '2001:0db8:0001:0002::9', '2001:DB8:1:2:ffff::']
  for (const address of same) assert.equal(householdOf(address), '2001:db8:1:2::/64')
  assert.equal(householdOf('2001:db8::1'), '2001:db8:0:0::/64')
  assert.equal(householdOf('::1'), '0:0:0:0::/64')
  assert.notEqual(householdOf('2001:db8:1:3::1'), householdOf('2001:db8:1:2::1'))
  for (const other of ['192.0.2.1', '::ffff:192.0.2.1', '']) assert.equal(householdOf(other), other)
})

test('no address of a player stays longer than was said', async () => {
  const box = relay()
  await box.play('2.2.0')
  assert.equal(box.counts.senders.by.size, 1)
  box.at += 10 * 60_000
  await box.counts.fetch(new Request('https://counts/watch'))
  assert.equal(box.counts.senders.by.size, 0)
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
  assert.equal(await ask('/v1/play', { method: 'POST', body: 'x'.repeat(5000) }), 413)
  assert.equal(await ask('/v1/play', { method: 'POST', body: '{"v":"2.2.0"}', headers }), 200)
  assert.deepEqual(passed, [{ version: '2.2.0', last: null, minutes: 10, from: '192.0.2.1' }])
})

test('what is behind the count is said in numbers, never with an address', async () => {
  const box = relay()
  box.sleep()
  const play = from =>
    box.counts.fetch(new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: '2.2.0', last: null, from }) }))
  for (const from of ['192.0.2.1', '192.0.2.1', '192.0.2.2']) assert.equal((await play(from)).status, 200)
  box.at += 30_000
  const answered = await box.counts.fetch(new Request('https://counts/counted'))
  const text = await answered.text()
  assert.ok(!text.includes('192.0.2'))
  const said = JSON.parse(text)
  assert.equal(said.playing, 3)
  assert.deepEqual(said.window, { seconds: 30, plays: 3, senders: 2, most: 2 })
  assert.deepEqual(said.minutes, [3])
})

test('the status page is given the two numbers and nothing else', async () => {
  const box = relay()
  box.sleep()
  await box.counts.fetch(new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: '2.2.0', last: null, from: '192.0.2.1' }) }))
  const env = { COUNTS: { idFromName: () => 'all', get: () => ({ fetch: async url => box.counts.fetch(new Request(url)) }) } }
  const now = await worker.fetch(new Request('https://relay/v1/now'), env)
  assert.deepEqual([now.status, await now.json()], [200, { playing: 1, today: 1, everyone: 1, since: '2026-12-22', days: [['2026-12-22', 1]] }])
  assert.equal((await worker.fetch(new Request('https://relay/v1/now', { method: 'POST' }), env)).status, 405)
})

test('everybody who ever played is counted once, from a day on, without knowing who', async () => {
  const box = relay()
  box.sleep()
  const play = async (last, day = undefined) => {
    const answered = await box.counts.fetch(new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: '2.2.0', last, from: `192.0.2.${++n}` }) }))
    return (await answered.json()).day
  }
  const everyone = async () => (await (await box.counts.fetch(new Request('https://counts/now'))).json()).everyone
  let n = 0
  // Three players of the day, as the relay knew them before it had a total.
  box.counts.countPlayer('2026-12-22', '2.2.0')
  box.counts.countPlayer('2026-12-22', '2.2.0')
  assert.equal(await everyone(), 2)
  const day = await play(null)
  assert.equal(await everyone(), 3)
  await play(day)
  assert.equal(await everyone(), 3, 'the same player, ten minutes later')
  await play('2026-12-20')
  assert.equal(await everyone(), 4, 'one who had played before the total began')
  box.at += 86_400_000
  assert.equal(await play(day), '2026-12-23')
  assert.equal(await everyone(), 4, 'one who comes back the next day')
  await play(null)
  assert.equal(await everyone(), 5)
  box.sleep()
  assert.equal(await everyone(), 5, 'kept while the object rests')
})

test('the total of all players has a channel of its own, where one is given', async () => {
  const box = relay({ ...ENV, CHANNEL_EVERYONE: '100000000000000005' })
  box.sleep()
  await box.counts.fetch(new Request('https://counts/', { method: 'POST', body: JSON.stringify({ version: '2.2.0', last: null, from: '192.0.2.1' }) }))
  await box.ring()
  assert.equal(box.shown[5], 'All players: 1')
  const { shown } = await (await box.counts.fetch(new Request('https://counts/counted'))).json()
  assert.equal(shown['100000000000000005'], 'All players: 1')
  assert.equal(names({ playing: 0, versions: [] }).EVERYONE, undefined)
})

test('of a refusal, only that it is one is read, and nothing may come with it', () => {
  assert.deepEqual(readRefused('{"refused":true}'), { refused: true })
  assert.deepEqual(readRefused(' { "refused" : false } '), { refused: false })
  for (const bad of ['', '[]', '[true]', 'null', 'true', '{}', '{"refused":1}', '{"refused":"true"}', '{"refused":null}', '{"v":"2.2.0"}', '{"refused":true,"v":"2.2.0"}'])
    assert.equal(readRefused(bad), null, bad)
  assert.equal(readRefused(`{"refused":true}${' '.repeat(200)}`), null)
})

test('who refused, and who came back, are counted by day and in all', async () => {
  const box = relay()
  assert.deepEqual((await box.counted()).refusals, { refused: 0, back: 0, days: [] })
  assert.deepEqual(await box.refuse(true), { status: 200, body: { counted: true } })
  await box.refuse(true, '192.0.2.2')
  // One minute before midnight in Paris, then one minute after it.
  box.at = Date.UTC(2026, 11, 22, 22, 59)
  await box.refuse(true, '192.0.2.3')
  assert.deepEqual((await box.counted()).refusals, { refused: 3, back: 0, days: [['2026-12-22', 3, 0]] })
  box.at = Date.UTC(2026, 11, 22, 23, 1)
  assert.deepEqual(await box.refuse(false, '192.0.2.2'), { status: 200, body: { counted: true } })
  await box.refuse(true, '192.0.2.4')
  box.sleep()
  const said = { refused: 4, back: 1, days: [['2026-12-22', 3, 0], ['2026-12-23', 1, 1]] }
  assert.deepEqual((await box.counted()).refusals, said, 'kept while the object rests')
  // Two years later the days shown are the last ones, and the total is still of all of them.
  box.at = Date.UTC(2028, 11, 22, 11)
  await box.play('2.2.0')
  await box.ring()
  assert.deepEqual((await box.counted()).refusals, said)
  for (let day = 1; day <= 70; day++) {
    box.at += 86_400_000
    await box.refuse(true)
  }
  const { refused, back, days } = (await box.counted()).refusals
  assert.deepEqual([refused, back, days.length, days.at(-1)], [74, 1, 60, [dayOf(box.at, 'Europe/Paris'), 1, 0]])
})

test('a refusal is no player, and is said to nobody but who holds the key', async () => {
  const box = relay()
  await box.play('2.2.0')
  await box.refuse(true, '192.0.2.2')
  await box.ring()
  assert.deepEqual(box.shown, { 1: 'Playing now: 1', 2: 'Players today: 1', 3: '2.2.0: 100%', 4: 'Other versions: 0%' })
  const open = await (await box.counts.fetch(new Request('https://counts/now'))).json()
  assert.deepEqual(Object.keys(open).sort(), ['days', 'everyone', 'playing', 'since', 'today'])
  assert.deepEqual([open.playing, open.today, open.everyone], [1, 1, 1])
  assert.ok(!JSON.stringify(await box.counted()).includes('192.0.2'), 'nor is an address, with the key')
  // Alone, it wakes nobody: there is no name to write.
  const quiet = relay()
  await quiet.refuse(true)
  assert.equal(quiet.alarmAt(), null)
  // From outside: the page with the counts does not exist without the key.
  const env = { READ_KEY: 'k'.repeat(40), COUNTS: { idFromName: () => 'all', get: () => ({ fetch: async url => box.counts.fetch(new Request(url)) }) } }
  const ask = authorization => worker.fetch(new Request('https://relay/v1/counts', { headers: authorization ? { authorization } : {} }), env)
  assert.equal((await ask()).status, 404)
  assert.equal((await ask('Bearer wrong')).status, 404)
  assert.equal((await (await ask(`Bearer ${env.READ_KEY}`)).json()).refusals.refused, 1)
})

test('one address has as many turns with refusals as with games, together', async () => {
  const box = relay()
  for (let i = 0; i < 15; i++) {
    assert.equal((await box.play('2.2.0', '2026-12-22')).status, 200)
    assert.equal((await box.refuse(true)).status, 200)
  }
  assert.equal((await box.refuse(true)).status, 429)
  assert.equal((await box.play('2.2.0')).status, 429)
  assert.equal((await box.refuse(true, '192.0.2.2')).status, 200)
  assert.equal((await box.counted()).refusals.refused, 16)
  box.at += 11 * 60_000
  assert.equal((await box.refuse(true)).status, 200)
})

test('the door of the refusals is as narrow as that of the games', async () => {
  const passed = []
  const env = {
    COUNTS: { idFromName: n => n, get: () => ({ fetch: async (url, init) => (passed.push([url, JSON.parse(init.body)]), Response.json({})) }) },
  }
  const ask = (path, init) => worker.fetch(new Request(`https://relay${path}`, init), env).then(r => r.status)
  const headers = { 'cf-connecting-ip': '192.0.2.1' }
  assert.equal(await ask('/v1/refused', {}), 405)
  assert.equal(await ask('/v1/refused', { method: 'PUT', body: '{"refused":true}' }), 405)
  assert.equal(await ask('/v1/refused', { method: 'POST', body: '{"v":"2.2.0"}' }), 400)
  assert.equal(await ask('/v1/refused', { method: 'POST', body: 'x'.repeat(5000) }), 413)
  assert.equal(await ask('/v1/refused/', { method: 'POST', body: '{"refused":true}' }), 404)
  // Nor is one taken where the games are told.
  assert.equal(await ask('/v1/play', { method: 'POST', body: '{"refused":true}' }), 400)
  assert.deepEqual(passed, [])
  assert.equal(await ask('/v1/refused', { method: 'POST', body: '{"refused":true}', headers }), 200)
  assert.deepEqual(passed, [['https://counts/refused', { refused: true, from: '192.0.2.1' }]])
})

test('the door takes the end of a game, and nothing else there', async () => {
  const passed = []
  const env = {
    COUNTS: { idFromName: n => n, get: () => ({ fetch: async (url, init) => (passed.push([url, JSON.parse(init.body)]), Response.json({})) }) },
  }
  const ask = (path, init) => worker.fetch(new Request(`https://relay${path}`, init), env).then(r => r.status)
  const headers = { 'cf-connecting-ip': '192.0.2.1' }
  assert.equal(await ask('/v1/stop', {}), 405)
  assert.equal(await ask('/v1/stop', { method: 'POST', body: '{"v":"2.2.0"}' }), 400)
  assert.equal(await ask('/v1/stop', { method: 'POST', body: 'x'.repeat(5000) }), 413)
  assert.deepEqual(passed, [])
  assert.equal(await ask('/v1/stop', { method: 'POST', body: '{"stop":1260,"for":60}', headers }), 200)
  assert.deepEqual(passed, [['https://counts/stop', { stop: 1260, minutes: 60, from: '192.0.2.1' }]])
})
