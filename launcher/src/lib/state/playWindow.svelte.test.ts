import { beforeEach, describe, expect, it } from 'vitest'
import { MINIMIZE_WHILE_PLAYING_KEY, PlayWindow } from './playWindow.svelte'

function controls() {
  const calls: string[] = []
  return {
    calls,
    window: {
      minimize: () => (calls.push('minimize'), Promise.resolve()),
      restore: () => (calls.push('restore'), Promise.resolve()),
    },
  }
}

describe('PlayWindow', () => {
  beforeEach(() => localStorage.removeItem(MINIMIZE_WHILE_PLAYING_KEY))

  it('is off by default and then leaves the window alone', () => {
    const c = controls()
    const pw = new PlayWindow(c.window)
    expect(pw.on).toBe(false)
    pw.playing()
    pw.ended()
    expect(c.calls).toEqual([])
  })

  it('minimises once the game plays and brings the window back when the run ends', () => {
    const c = controls()
    const pw = new PlayWindow(c.window)
    pw.set(true)
    pw.playing()
    pw.playing()
    pw.ended()
    pw.ended()
    expect(c.calls).toEqual(['minimize', 'restore'])
  })

  it('keeps the choice between starts', () => {
    new PlayWindow(controls().window).set(true)
    expect(new PlayWindow(controls().window).on).toBe(true)
  })

  it('does not restore a window it did not minimise (turned on mid-run)', () => {
    const c = controls()
    const pw = new PlayWindow(c.window)
    pw.ended()
    pw.set(true)
    pw.ended()
    expect(c.calls).toEqual([])
  })
})
