import { beforeEach, expect, test } from 'vitest'
import { UI_SCALE_KEY, UiScale } from './uiscale.svelte'

beforeEach(() => localStorage.clear())

test('auto when nothing is stored', () => {
  expect(new UiScale().setting).toBe('auto')
})

test('reads the stored number', () => {
  localStorage.setItem(UI_SCALE_KEY, '1.15')
  expect(new UiScale().setting).toBe(1.15)
})

test('anything unreadable is auto', () => {
  for (const bad of ['', 'big', 'NaN', '0', '-1', 'Infinity']) {
    localStorage.setItem(UI_SCALE_KEY, bad)
    expect(new UiScale().setting, bad).toBe('auto')
  }
})

test('set keeps the choice for the next start', () => {
  const scale = new UiScale()
  scale.set(0.9)
  expect(scale.setting).toBe(0.9)
  expect(localStorage.getItem(UI_SCALE_KEY)).toBe('0.9')
  scale.set('auto')
  expect(localStorage.getItem(UI_SCALE_KEY)).toBe('auto')
  expect(new UiScale().setting).toBe('auto')
})
