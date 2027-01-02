import { afterEach, expect, test } from 'vitest'
import type { StartCheck } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { goneNotice, startQuestions } from './startCheck'

const CLEAR: StartCheck = {
  missing: [],
  missingCount: 0,
  archives: 79,
  notTheGame: false,
  room: null,
  memory: null,
  gone: [],
  hungry: null,
  metal: false,
}

afterEach(() => i18n.setLang('en'))

test('a clear start asks nothing', () => {
  expect(startQuestions(CLEAR)).toEqual([])
})

test('missing files are named, the first ones and how many', () => {
  const one = startQuestions({ ...CLEAR, missing: ['audio.rpf'], missingCount: 1 })
  expect(one.map((q) => [q.title, q.body])).toEqual([
    [
      'Game files are missing',
      'audio.rpf is not in the game folder: the game may stop while loading. Copy the whole game again from your Xbox.',
    ],
  ])
  const four = { ...CLEAR, missing: ['a.rpf', 'b.rpf', 'c.rpf'], missingCount: 4 }
  expect(startQuestions(four)[0]?.body).toMatch(/^4 files are not in the game folder \(a\.rpf, b\.rpf, c\.rpf…\): /)
  i18n.setLang('fr')
  expect(startQuestions(four)[0]?.body).toMatch(/^4\sfichiers ne sont pas dans le dossier du jeu \(a\.rpf, /)
  // Other files are another question.
  expect(one[0]?.about).not.toBe(startQuestions(four)[0]?.about)
})

test('a file whose copy did not finish is asked about before the start, preparation included', () => {
  const short = 'levels.rpf (20.6 / 76.2 GB)'
  for (const kind of ['play', 'shaders'] as const) {
    const [question, ...more] = startQuestions({ ...CLEAR, short }, kind)
    expect(more).toEqual([])
    expect(question?.body).toMatch(/^A file of your game is not complete: levels\.rpf \(20\.6 \/ 76\.2 GB\)\. /)
    expect(question?.stop).toBeUndefined()
  }
})

test('a folder without the game in it is a refusal, and nothing else is asked', () => {
  const none = { ...CLEAR, missing: ['anim.rpf', 'appdata0.rpf', 'audio.rpf'], missingCount: 78, notTheGame: true }
  const room = { drive: 'D:', free: 0, needed: 5 }
  const [stop, ...more] = startQuestions({ ...none, room }, 'play', 'D:\\Copy')
  expect(more).toEqual([])
  expect(stop).toMatchObject({ stop: true, title: 'This is not the whole game' })
  expect(stop?.body).toMatch(
    /^78 of the game’s 79 data files are not in D:\\Copy \(anim\.rpf, appdata0\.rpf, audio\.rpf…\)\. Choose the folder /,
  )
  const one = { ...CLEAR, missing: ['appdata0.rpf'], missingCount: 1, notTheGame: true }
  expect(startQuestions(one, 'shaders', 'D:\\Copy')[0]?.body).toMatch(/^appdata0\.rpf is not in D:\\Copy, /)
})

test('a drive without the room is told with what is free and what it takes', () => {
  const room = { drive: 'D:', free: 3.2 * 1024 ** 3, needed: 4.99 * 1024 ** 3 }
  const [question] = startQuestions({ ...CLEAR, room })
  expect(question?.title).toBe('Not enough room for the shaders')
  expect(question?.body).toMatch(/^There is 3\.2 GiB free on drive D:, and preparing the shaders takes about 5 GiB\. /)
  i18n.setLang('fr')
  expect(startQuestions({ ...CLEAR, room })[0]?.body).toMatch(/^Il reste 3,2 GiB sur le disque D:, /)
  // The files first: without them the room does not matter.
  const both = startQuestions({ ...CLEAR, missing: ['audio.rpf'], missingCount: 1, room })
  expect(both.map((q) => q.title)).toEqual(['Il manque des fichiers du jeu', 'Pas assez de place pour les shaders'])
})

test('a memory too small is told with what the game needs, and with its own remedy', () => {
  const GB = 1024 ** 3
  const memory = { why: 'setting', has: 35.8 * GB, needed: 39 * GB, drive: 'D:' } as const
  const [question] = startQuestions({ ...CLEAR, memory })
  expect(question?.title).toBe('Windows may run out of memory')
  expect(question?.body).toMatch(
    / about 39 GB of memory and pagefile together, and this PC has 35: .* PC Setup enlarges/,
  )
  expect(question?.setup).toBe(true)
  // The shaders alone take little of it.
  expect(startQuestions({ ...CLEAR, memory }, 'shaders')).toEqual([])

  const [restart] = startQuestions({ ...CLEAR, memory: { ...memory, why: 'restart' } })
  expect(restart?.body).toMatch(/^Restart Windows first: .* 35 GB with the memory/)
  const [drive] = startQuestions({ ...CLEAR, memory: { ...memory, why: 'drive' } })
  expect(drive?.body).toContain('drive D: leaves Windows 35.')
  expect([restart?.setup, drive?.setup]).toEqual([undefined, undefined])
  // Another remedy, or another size, is another question.
  const smaller = startQuestions({ ...CLEAR, memory: { ...memory, has: 21 * GB } })[0]
  expect(new Set([question, restart, drive, smaller].map((q) => q?.about)).size).toBe(4)
  i18n.setLang('fr')
  expect(startQuestions({ ...CLEAR, memory })[0]?.body).toContain('Configuration PC agrandit le fichier d’échange')
})

test('the files that went are named with their folder, three at most', () => {
  const body = goneNotice(['dlss\\nvngx_dlss.dll'], 'C:\\Mandy\\bin').body
  expect(body).toMatch(/^Not in C:\\Mandy\\bin: dlss\\nvngx_dlss\.dll\. .*quarantine/)
  expect(goneNotice(['a', 'b', 'c', 'd'], 'bin').body).toContain(': a, b, c…. ')
})
