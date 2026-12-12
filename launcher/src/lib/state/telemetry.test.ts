import { expect, test } from 'vitest'
import { parseTelemetry } from './telemetry'

test('fps with the frame time', () => {
  expect(parseTelemetry('57.3 fps, 17.4 ms/frame')).toEqual({ fps: 57.3, frameMs: 17.4 })
})

test('fps alone, any case', () => {
  expect(parseTelemetry('60 FPS')).toEqual({ fps: 60, frameMs: null })
  expect(parseTelemetry('[overlay] 144.5 Fps')).toEqual({ fps: 144.5, frameMs: null })
})

test('no number before "fps": nothing', () => {
  expect(parseTelemetry('fps 60')).toBeNull()
  expect(parseTelemetry('nothing here')).toBeNull()
})
