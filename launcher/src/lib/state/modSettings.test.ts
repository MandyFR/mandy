import { expect, test } from 'vitest'
import { isNumber, isOn, kindOf, switched } from './modSettings'

const setting = (key: string, value: string) => ({ section: '', key, nth: 0, value })

test('what a value looks like says how it is shown; 1 and 0 are a switch where the name asks', () => {
  for (const value of ['true', 'False', 'ON', 'no', 'Enabled'])
    expect(kindOf(setting('x', value)), value).toBe('switch')
  for (const key of ['Enabled', 'bLog', 'ShowMap', 'auto_update', 'hud_visible']) {
    expect(kindOf(setting(key, '1')), key).toBe('switch')
    expect(kindOf(setting(key, '2')), key).toBe('number')
  }
  for (const value of ['1', '0', '-3', '2.50']) expect(kindOf(setting('Volume', value)), value).toBe('number')
  for (const value of ['', '0x1F', '1,5', 'F7', '1.', 'true story']) {
    expect(kindOf(setting('Key', value)), value).toBe('text')
  }
})

test('a switch keeps the way the file writes it', () => {
  const pairs = [
    ['true', 'false'],
    ['True', 'False'],
    ['ON', 'OFF'],
    ['Yes', 'No'],
    ['enabled', 'disabled'],
    ['1', '0'],
  ] as const
  for (const [on, off] of pairs) {
    expect([switched(on), switched(off)], on).toEqual([off, on])
    expect([isOn(on), isOn(off)], on).toEqual([true, false])
  }
})

test('a number is typed as the file has it', () => {
  expect(['1', '-2.5', '', '1e5', '1,5', ' 1'].map(isNumber)).toEqual([true, true, false, false, false, false])
})
