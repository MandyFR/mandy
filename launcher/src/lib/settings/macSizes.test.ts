import { expect, test } from 'vitest'
import type { GameDisplay } from '../backend/types'
import { sizesHere } from './macSizes'

const OWN: GameDisplay = {
  id: '\\\\.\\DISPLAY1',
  number: 1,
  name: '',
  width: 3456,
  height: 2234,
  primary: true,
  builtin: true,
}
const BESIDE: GameDisplay = {
  ...OWN,
  id: '\\\\.\\DISPLAY2',
  number: 2,
  width: 3840,
  height: 2160,
  primary: false,
  builtin: false,
}
const SIZES = ['3840x2160', '3456x2160', '3024x1890', '2560x1440', '2304x1440', '1920x1080', '1728x1080']
const OF_MACS = ['3456x2160', '3024x1890', '2304x1440', '1728x1080']
const WIDE = ['3840x2160', '2560x1440', '1920x1080']
const on = (gameDisplay: string, resolution = 'default') => ({ gameDisplay, resolution })

const NONE = { own: [], others: WIDE }

test("a MacBook's own screen has the sizes of its shape, apart from all others", () => {
  expect(sizesHere(SIZES, on('last'), [OWN, BESIDE])).toEqual({ own: OF_MACS, others: WIDE })
  expect(sizesHere(SIZES, on(OWN.id.toLowerCase()), [OWN, BESIDE])).toEqual({ own: OF_MACS, others: WIDE })
})

test('none larger than that screen', () => {
  const air = { ...OWN, width: 2560, height: 1664 }
  expect(sizesHere(SIZES, on('primary'), [air])).toEqual({ own: ['2304x1440', '1728x1080'], others: WIDE })
})

test('a screen beside the Mac, a PC and a screen nobody knows yet have none of them', () => {
  expect(sizesHere(SIZES, on(BESIDE.id), [OWN, BESIDE])).toEqual(NONE)
  const lid = [{ ...BESIDE, primary: true }]
  for (const displays of [lid, [], null]) expect(sizesHere(SIZES, on('last'), displays)).toEqual(NONE)
})

test('the one that is chosen stays, wherever the game opens', () => {
  expect(sizesHere(SIZES, on('last', '2304x1440'), [{ ...BESIDE, primary: true }])).toEqual({
    own: [],
    others: ['3840x2160', '2560x1440', '2304x1440', '1920x1080'],
  })
})

test("a PC's sizes of that shape are offered everywhere, and fill a MacBook's own screen", () => {
  const all = ['3840x2400', '2560x1600', '2304x1440', '1920x1200', '1920x1080']
  expect(sizesHere(all, on('last'), [{ ...BESIDE, builtin: undefined, primary: true }])).toEqual({
    own: [],
    others: ['3840x2400', '2560x1600', '1920x1200', '1920x1080'],
  })
  expect(sizesHere(all, on('last'), [OWN])).toEqual({
    own: ['2560x1600', '2304x1440', '1920x1200'],
    others: ['3840x2400', '1920x1080'],
  })
})
