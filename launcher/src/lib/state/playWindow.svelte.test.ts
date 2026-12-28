import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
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
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('is off by default and then leaves the window alone', () => {
    const c = controls()
    const pw = new PlayWindow(c.window)
    expect(pw.on).toBe(false)
    pw.playing()
    pw.ended()
    expect(c.calls).toEqual([])
  })

  it('is on by default on a Mac, until the player turns it off', () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    const c = controls()
    const pw = new PlayWindow(c.window)
    expect(pw.on).toBe(true)
    pw.playing()
    pw.ended()
    expect(c.calls).toEqual(['minimize', 'restore'])
    pw.set(false)
    expect(new PlayWindow(controls().window).on).toBe(false)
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
