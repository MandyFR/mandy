import { afterEach, beforeEach, describe, expect, test } from 'vitest'
import { watchKeys } from './keys'

describe('watchKeys (who goes about with the keyboard sees where they are)', () => {
  let stop: () => void
  const on = () => document.documentElement.hasAttribute('data-keys')
  const press = (key: string) => document.body.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
  const click = () => document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  beforeEach(() => {
    stop = watchKeys()
  })
  afterEach(() => stop())

  test('a press of the mouse rings nothing, whatever takes the focus after it', () => {
    expect(on()).toBe(false)
    click()
    expect(on()).toBe(false)
  })
  test('the keys that move the focus do, until the next press of the mouse', () => {
    for (const key of ['Tab', 'ArrowLeft', 'ArrowDown', 'Home', 'End']) {
      press(key)
      expect(on(), key).toBe(true)
      click()
      expect(on(), key).toBe(false)
    }
  })
  test('no other key does: Alt+Tab to the game and back rang the button that was pressed', () => {
    for (const key of ['Alt', 'Meta', 'Shift', 'Escape', 'Enter', ' ', 'a']) press(key)
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', altKey: true, bubbles: true }))
    expect(on()).toBe(false)
  })
  test('it stops with the app', () => {
    press('Tab')
    stop()
    expect(on()).toBe(false)
    press('Tab')
    expect(on()).toBe(false)
  })
})
