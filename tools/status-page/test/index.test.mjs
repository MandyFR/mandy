// node --test tools/status-page/test/index.test.mjs   (no account, no network)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'

import worker, { Looks, places } from '../src/index.js'

const page = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8')
const SITE = 'https://site.example/'
const OWN = 'https://site.example/numbers'
const ENV = {
  WATCH: `site|${SITE};forge|https://forge.example/health;github|https://hub.example/;gtahub|https://other.example/`,
  RELEASES: 'forge|https://forge.example/releases;github|https://hub.example/releases',
  ITS_OWN: OWN,
  NOTICE_FROM: '2026-12-31T11:00:00Z',
  NOTICE_UNTIL: '2026-12-31T17:30:00Z',
  NOTICE_FR: 'fr',
  NOTICE_EN: 'en',
}
const T = Date.UTC(2026, 11, 31, 14, 0, 0) / 1000
const out = (tag, n) => ({ tag_name: tag, assets: [{ name: 'Mandy.exe', download_count: n }, { name: 'SHA256SUMS.txt', download_count: 9999 }] })

function looks() {
  const db = new DatabaseSync(':memory:')
  const sql = { exec: (text, ...values) => { const s = db.prepare(text); const rows = /^\s*SELECT/i.test(text) ? s.all(...values) : (s.run(...values), []); return { toArray: () => rows } } }
  const box = { at: T, down: new Set(), asked: [], says: {}, count: () => Response.json({ playing: 30, today: 40, everyone: 500, since: '2026-12-25', days: [['2026-12-24', 1], ['2026-12-31', 40]] }) }
  box.says['https://forge.example/releases'] = [out('v2.2.6', 10), out('v2.2.5', 5)]
  box.says['https://hub.example/releases'] = [out('v2.2.6', 100), out('v2.2.10', 1)]
  const it = new Looks({ storage: { sql } }, { ...ENV, COUNT: { fetch: async () => box.count() } })
  it.now = () => box.at
  it.send = async (url, init) => {
    box.asked.push(url)
    assert.equal(init.headers.authorization, undefined)
    if ([...box.down].some(host => url.startsWith(host))) throw new TypeError('no route')
    return Response.json(box.says[url] ?? {})
  }
  box.look = async (n = 1) => { for (; n > 0; n--) { await it.look(); box.at += 60 } }
  box.lines = (d = '24h') => Object.fromEntries(it.state(d).services.map(s => [s[0], s[1]]))
  return Object.assign(box, { it })
}

/** What the server's page answers for each length of time. */
function past(b) {
  const curve = (from, to, step, n) => Array.from({ length: Math.floor((to - from) / step) }, (_, i) => [from + i * step, n])
  const bars = Array.from({ length: 48 }, () => 100)
  const rest = { maintenant: T - 60, record: [612, T - 90_000], services: [['maj', true, bars], ['copies', true, bars], ['site', true, bars], ['protection', true, bars], ['sauvegarde', false, bars]], pannes: [['forge', T - 200_000, T - 199_000], ['site', T - 60, null]] }
  b.says[`${OWN}?d=24h`] = { ...rest, enjeu: curve(T - 86_400, T, 300, 200) }
  b.says[`${OWN}?d=7j`] = { ...rest, enjeu: curve(T - 6 * 86_400, T, 1800, 300) }
  b.says[`${OWN}?d=30j`] = { ...rest, enjeu: curve(T - 6 * 86_400, T, 7200, 400) }
}

test('places are read from one line, and nothing but https is asked', () => {
  assert.deepEqual(places(' a|https://a/ ; b|http://b/;|https://c/;d'), [['a', 'https://a/']])
  assert.deepEqual(places(undefined), [])
})

test('one lost answer is no failure, two are, and it has an end', async () => {
  const b = looks()
  await b.look()
  b.down.add('https://forge.example/')
  await b.look()
  assert.deepEqual([b.lines().forge, b.it.state('24h').pannes], [true, []])
  b.down.clear()
  await b.look()
  b.down.add('https://forge.example/')
  const began = b.at
  await b.look(3)
  assert.deepEqual([b.lines().forge, b.it.state('24h').pannes], [false, [['forge', began, null]]])
  b.down.clear()
  const ended = b.at
  await b.look()
  assert.deepEqual([b.lines().forge, b.it.state('24h').pannes], [true, [['forge', began, ended]]])
  const bars = b.it.state('24h').services.find(s => s[0] === 'forge')[2]
  assert.deepEqual([bars.length, bars.at(-1), bars.at(-2)], [48, 42.9, null])
})

test('one that is down already at the first look is so since the announced work began', async () => {
  const b = looks()
  b.down.add(SITE)
  await b.look()
  const s = b.it.state('24h')
  assert.deepEqual([b.lines().site, s.pannes, s.avis], [false, [['site', T - 3 * 3600, null]], { fr: 'fr', en: 'en' }])
  b.at = Date.UTC(2026, 11, 31, 17, 30, 0) / 1000
  assert.equal(b.it.state('24h').avis, null, 'its time is over')
})

test('the two copies are one line, and an address that sends on to another host is down', async () => {
  const b = looks()
  await b.look()
  const from = b.it.send
  b.it.send = async (url, init) => (url === 'https://other.example/' ? Object.defineProperty(new Response('ok'), 'url', { value: 'https://elsewhere.example/' }) : from(url, init))
  await b.look(2)
  assert.deepEqual(b.lines(), { copies: false, forge: true, joueurs: true, site: true })
})

test('without the server nothing is made up: no record, no peak, no downloads of today', async () => {
  const b = looks()
  b.down.add(SITE).add('https://forge.example/')
  await b.look(3)
  const s = b.it.state('24h')
  assert.deepEqual([s.record, s.pic, s.pris, s.partiel, s.total, s.version], [null, null, null, true, 101, ['2.2.6', 100]])
  assert.deepEqual(s.enjeu.map(p => p[1]), [30, 30, 30])
  assert.deepEqual(s.joueurs, [30, 40, 500, '2026-12-25', [['2026-12-31', 40]]])
})

test('once the server is back all its past is taken, once, and ours goes on', async () => {
  const b = looks()
  b.down.add(SITE)
  await b.look(5)
  b.down.clear()
  past(b)
  await b.look(3)
  assert.equal(b.asked.filter(u => u === `${OWN}?d=30j`).length, 1)
  const day = b.it.state('24h')
  assert.deepEqual([day.pasj, day.pic, day.record[0], day.enjeu.at(-1)[1], day.enjeu.at(-10)[1]], [300, 200, 612, 30, 200])
  assert.ok(day.enjeu.length > 280, `${day.enjeu.length}`)
  assert.deepEqual(day.services.map(s => s[0]), ['maj', 'copies', 'forge', 'joueurs', 'site', 'protection', 'sauvegarde'])
  assert.equal(day.services.at(-1)[1], false, 'a line of the server is said as it says it')
  assert.deepEqual(day.services[1][2].slice(0, 3), [100, 100, 100])
  assert.deepEqual(day.pannes, [['site', T - 3 * 3600, T + 300], ['forge', T - 200_000, T - 199_000]])
  const month = b.it.state('30j')
  assert.deepEqual([month.pasj, month.enjeu[0][1], month.enjeu.at(-30)[1]], [1800, 300, 200])
  assert.ok(month.enjeu[0][0] <= T - 5.9 * 86_400)
  b.count = () => Response.json({ playing: 700, today: 900 })
  await b.look()
  assert.equal(b.it.state('24h').record[0], 700)
  b.down.add(SITE)
  await b.look(2)
  assert.deepEqual(Object.keys(b.lines()), ['copies', 'forge', 'joueurs', 'site'], 'its own lines are not known while it is down')
})

test('a past that was kept elsewhere is put in, and the server fills what it lacks', async () => {
  const b = looks()
  past(b)
  b.down.add(SITE)
  b.count = () => Response.json({ playing: 650, today: 900 })
  await b.look(2)
  const old = b.says[`${OWN}?d=24h`]
  const cut = T - 36_000
  b.it.before([{ ...old, enjeu: old.enjeu.filter(p => p[0] < cut) }], T)
  let s = b.it.state('24h')
  assert.deepEqual([s.record, s.enjeu.length], [[650, T], 168])
  b.down.clear()
  await b.look()
  s = b.it.state('24h')
  assert.deepEqual([s.record, s.enjeu.length > 280], [[650, T], true])
})

test('downloads are added over the places, by version, and a day counts from its start', async () => {
  const b = looks()
  await b.look()
  let s = b.it.state('24h')
  assert.deepEqual([s.total, s.partiel, s.parversion, s.pris], [116, false, [['2.2.10', 1], ['2.2.6', 110], ['2.2.5', 5]], null])
  b.at += 86_400
  await b.look()
  b.says['https://hub.example/releases'] = [out('v2.2.6', 107), out('v2.2.10', 1)]
  b.at += 700
  await b.look()
  s = b.it.state('24h')
  assert.deepEqual([s.total, s.pris], [123, 7])
  b.down.add('https://hub.example/')
  b.at += 700
  await b.look()
  assert.equal(b.it.state('24h').total, 123, 'a place that does not answer keeps its last count')
})

test('a counter that says nonsense is down', async () => {
  const b = looks()
  await b.look()
  b.count = () => Response.json({ playing: '<b>', today: 1 })
  await b.look(2)
  assert.deepEqual([b.it.state('24h').joueurs, b.lines().joueurs], [null, false])
})

test('a reader has the services asked when the clock is late, once for all who ask', async () => {
  const b = looks()
  const read = () => b.it.fetch(new Request('https://status/?d=1h')).then(r => r.json())
  await Promise.all([read(), read()])
  const once = b.asked.length
  b.at += 60
  await read()
  assert.equal(b.asked.length, once, 'not late yet')
  b.at += 60
  await read()
  assert.ok(b.asked.length > once)
})

test('only the numbers are asked of the worker, and only to be read', async () => {
  const b = looks()
  await b.look()
  const env = { LOOKS: { idFromName: x => x, get: () => ({ fetch: async url => b.it.fetch(new Request(url)) }) } }
  const ask = (path, method = 'GET') => worker.fetch(new Request('https://status.example' + path, { method }), env)
  assert.equal((await (await ask('/etat/donnees?d=1h')).json()).services.length, 4)
  assert.equal((await ask('/etat/donnees?d=toString')).status, 200)
  assert.deepEqual([(await ask('/look')).status, (await ask('/etat/donnees', 'POST')).status], [404, 405])
})

test('the page asks this worker, and has its files', () => {
  new Function(page.match(/<script>([\s\S]*)<\/script>/)[1])
  assert.ok(page.includes("fetch('/etat/donnees?d='"))
  for (const [, file] of page.matchAll(/["(](\/etat\/[a-z]+\.[a-z0-9]+)/g)) readFileSync(new URL('../public' + file, import.meta.url))
})
