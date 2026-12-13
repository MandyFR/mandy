// A pure reader for the game's log lines (legacy ingestLogMetrics): a frame-rate line means the title is running.

export interface Telemetry {
  fps: number
  frameMs: number | null
}

const FPS = /\b(\d+(?:\.\d+)?)\s*fps(?:,\s*(\d+(?:\.\d+)?)\s*ms\/frame)?/i

/** "57.3 fps, 17.4 ms/frame" gives the fps and the frame time; "60 FPS" gives the fps alone. */
export function parseTelemetry(text: string): Telemetry | null {
  const match = FPS.exec(text)
  if (!match) return null
  const fps = Number.parseFloat(match[1] ?? '')
  if (!Number.isFinite(fps)) return null
  const ms = match[2] === undefined ? Number.NaN : Number.parseFloat(match[2])
  return { fps, frameMs: Number.isFinite(ms) ? ms : null }
}
