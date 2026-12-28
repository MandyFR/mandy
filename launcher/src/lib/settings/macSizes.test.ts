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
const WIDE = ['3840x2160', '2560x1440', '1920x1080']
const on = (gameDisplay: string, resolution = 'default') => ({ gameDisplay, resolution })

test("a MacBook's own screen has the sizes of its shape as well", () => {
  expect(sizesHere(SIZES, on('last'), [OWN, BESIDE])).toEqual(SIZES)
  expect(sizesHere(SIZES, on(OWN.id.toLowerCase()), [OWN, BESIDE])).toEqual(SIZES)
})

test('none larger than that screen', () => {
  const air = { ...OWN, width: 2560, height: 1664 }
  expect(sizesHere(SIZES, on('primary'), [air])).toEqual(SIZES.filter((s) => !['3456x2160', '3024x1890'].includes(s)))
})

test('a screen beside the Mac, a PC and a screen nobody knows yet have none of them', () => {
  expect(sizesHere(SIZES, on(BESIDE.id), [OWN, BESIDE])).toEqual(WIDE)
  const lid = [{ ...BESIDE, primary: true }]
  expect(sizesHere(SIZES, on('last'), lid)).toEqual(WIDE)
  expect(sizesHere(SIZES, on('last'), [])).toEqual(WIDE)
  expect(sizesHere(SIZES, on('last'), null)).toEqual(WIDE)
})

test('the one that is chosen stays, wherever the game opens', () => {
  expect(sizesHere(SIZES, on('last', '2304x1440'), [{ ...BESIDE, primary: true }])).toEqual([
    '3840x2160',
    '2560x1440',
    '2304x1440',
    '1920x1080',
  ])
  expect(sizesHere(['default', ...WIDE], on('last'), null)).toEqual(['default', ...WIDE])
})
