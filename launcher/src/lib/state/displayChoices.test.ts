import { beforeEach, expect, test } from 'vitest'
import type { GameDisplay } from '../backend/types'
import { i18n } from '../i18n/index.svelte'
import { displayChoices } from './displayChoices'

const LEFT = '\\\\?\\DISPLAY#LEFT#uid1'
const screen = (id: string, number: number, name: string): GameDisplay => ({
  id,
  number,
  name,
  width: 2560,
  height: 1440,
  primary: number === 1,
})
const all = [screen('\\\\?\\DISPLAY#MAIN#uid2', 1, 'Sample 27'), screen(LEFT, 2, '')]

beforeEach(() => i18n.setLang('en'))

test('each connected display is a choice, by name and number', () => {
  const labels = displayChoices({ gameDisplay: 'last', gameDisplayName: '' }, all).map((c) => c.label)
  expect(labels).toEqual(['1: Sample 27 (2560×1440)', '2: Display (2560×1440)'])
  expect(displayChoices({ gameDisplay: 'primary', gameDisplayName: '' }, null)).toEqual([])
})

test('the display chosen keeps its place, connected or not', () => {
  const chosen = { gameDisplay: LEFT.toLowerCase(), gameDisplayName: 'Old one' }
  expect(displayChoices(chosen, all).map((c) => c.value)).toEqual([all[0]!.id, chosen.gameDisplay])
  expect(displayChoices(chosen, [all[0]!]).at(-1)).toEqual({
    value: chosen.gameDisplay,
    label: 'Old one (not connected)',
  })
  // Not looked for yet: nothing is said of it.
  expect(displayChoices(chosen, null)).toEqual([{ value: chosen.gameDisplay, label: 'Old one' }])
})
