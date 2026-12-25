// node --test tools/live-count/test/watch.test.mjs   (no account, no network)
import assert from 'node:assert/strict'
import { test } from 'node:test'

import worker from '../src/index.js'
import { Watch, pages } from '../src/watch.js'

const ENV = { DISCORD_BOT_TOKEN: 'secret-token', CHANNEL_REPORTS: '100000000000000009', WATCH: 'Le site|https://one.example/;La forge|https://two.example/health' }

function guard(env = ENV) {
  const kept = new Map()
  const box = { at: Date.UTC(2026, 11, 25, 5, 0, 0), down: new Set(), said: [], discord: () => new Response(null, { status: 200 }) }
  const watch = new Watch(k => kept.get(k), (k, v) => kept.set(k, v), env, () => box.at, async (url, init) => {
    if (url.startsWith('https://discord.com/')) {
      assert.equal(init.headers.authorization, 'Bot secret-token')
      const answered = box.discord()
      if (answered.ok) box.said.push(JSON.parse(init.body))
      return answered
    }
    assert.equal(init.headers.authorization, undefined)
    if (box.down.has(url)) throw new TypeError('no route')
    return new Response('ok')
  })
  box.look = async () => {
    await watch.look()
    box.at += 120_000
  }
  return box
}

test('a page is said lost after two looks, once, and back with how long it was', async () => {
  const box = guard()
  await box.look()
  assert.equal(box.said.length, 0)
  box.down.add('https://one.example/').add('https://two.example/health')
  await box.look()
  assert.equal(box.said.length, 0, 'one lost answer is not a failure')
  await box.look()
  await box.look()
  assert.equal(box.said.length, 1)
  assert.match(box.said[0].content, /^@here .*Le site et La forge ne répondent plus.* depuis <t:\d+:t>\.$/)
  assert.deepEqual(box.said[0].allowed_mentions, { parse: ['everyone'] })
  box.down.clear()
  await box.look()
  await box.look()
  assert.equal(box.said.length, 2)
  assert.match(box.said[1].content, /Le site et La forge répondent de nouveau\*\*, après 6 minutes\.$/)
  assert.deepEqual(box.said[1].allowed_mentions, { parse: [] })
})

test('a short hole is said nothing of, and Discord away is told again later', async () => {
  const box = guard()
  box.down.add('https://one.example/')
  await box.look()
  box.down.clear()
  await box.look()
  assert.equal(box.said.length, 0)
  box.down.add('https://two.example/health')
  box.discord = () => new Response(null, { status: 500 })
  const log = console.error
  console.error = () => {}
  await box.look()
  await box.look()
  console.error = log
  assert.equal(box.said.length, 0)
  box.discord = () => new Response(null, { status: 200 })
  await box.look()
  assert.match(box.said[0].content, /La forge ne répond plus/)
})

test('nothing is looked at without a list, a channel or a token', async () => {
  for (const without of [{ WATCH: '' }, { CHANNEL_REPORTS: '' }, { DISCORD_BOT_TOKEN: '' }]) {
    const box = guard({ ...ENV, ...without })
    box.down.add('https://one.example/')
    await box.look()
    await box.look()
    assert.equal(box.said.length, 0)
  }
  assert.deepEqual(pages('a|http://no;b;|https://x;c|https://y '), [['c', 'https://y']])
})

test('the clock asks the object to look', async () => {
  const asked = []
  await worker.scheduled({}, { COUNTS: { idFromName: () => 'all', get: () => ({ fetch: async url => (asked.push(url), new Response()) }) } })
  assert.deepEqual(asked, ['https://counts/watch'])
})
