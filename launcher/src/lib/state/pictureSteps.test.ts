import { describe, expect, test } from 'vitest'
import type { GameDisplay } from '../backend/types'
import { pictureSteps } from './pictureSteps'

const display = (id: string, width: number, height: number, builtin: boolean, primary = true): GameDisplay => ({
  id,
  number: 1,
  name: id,
  width,
  height,
  primary,
  builtin,
})
const OWN = display('one', 3456, 2234, true)
const metalfx = { upscaler: 'dlss', upscaler_mode: 'performance', frame_generation: '2x', frame_rate: 'default' }

describe('the picture on its way to a Mac’s screen', () => {
  test('is computed small, made larger by MetalFX, and fills the screen below the camera', () => {
    expect(pictureSteps({ gameDisplay: 'last', resolution: '2304x1440' }, metalfx, [OWN])).toEqual({
      game: [1152, 720],
      made: [2304, 1440],
      screen: [3456, 2160],
      whole: [3456, 2234],
      fps: { game: 30, shown: 60 },
    })
  })

  test('keeps its shape on a screen of another', () => {
    const steps = pictureSteps({ gameDisplay: 'last', resolution: '2560x1440' }, metalfx, [OWN])
    expect(steps?.screen).toEqual([3456, 1944])
  })

  test('is as large as the game computes it without an upscaler', () => {
    for (const values of [
      { ...metalfx, upscaler: 'off' },
      { ...metalfx, upscaler_mode: 'native' },
    ]) {
      expect(pictureSteps({ gameDisplay: 'last', resolution: '1728x1080' }, values, [OWN])?.game).toEqual([1728, 1080])
    }
  })

  test('has the size that fills the Mac’s own screen where none is chosen, and is not told on another', () => {
    expect(pictureSteps({ gameDisplay: 'last', resolution: 'default' }, metalfx, [OWN])?.made).toEqual([2304, 1440])
    const beside = display('two', 3840, 2160, false)
    expect(pictureSteps({ gameDisplay: 'last', resolution: 'default' }, metalfx, [beside])).toBeNull()
  })

  test('goes to the screen that is chosen; with none known the rest is told', () => {
    const beside = display('two', 3840, 2160, false, false)
    expect(pictureSteps({ gameDisplay: 'TWO', resolution: '1920x1080' }, metalfx, [OWN, beside])?.screen).toEqual([
      3840, 2160,
    ])
    expect(pictureSteps({ gameDisplay: 'last', resolution: '1920x1080' }, metalfx, null)?.screen).toBeNull()
  })

  test('says no number of pictures where the game is held to none', () => {
    const fps = (more: Record<string, string>) =>
      pictureSteps({ gameDisplay: 'last', resolution: '2304x1440' }, { ...metalfx, ...more }, [OWN])?.fps
    expect(fps({ frame_rate: '60', frame_generation: 'off' })).toEqual({ game: 60, shown: 60 })
    expect(fps({ frame_rate: 'unlimited' })).toBeNull()
  })
})
