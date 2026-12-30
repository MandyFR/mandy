import { versionName } from '../../lib/version'
import type { BenchmarkRun, BenchmarkSummary } from '../../lib/backend/types'
import mandyLogo from '../../assets/logo/mandy-logo-full.svg'
import virageIcon from '../../assets/logo/virage-icon.png'

interface ReportLocale {
  /** The chart's three groups: mean FPS, FPS at the p95 frame time, FPS at the p99 frame time. */
  metrics: [string, string, string]
  name: (run: BenchmarkRun) => string
  number: (value: number) => string
  settings: (run: BenchmarkRun) => string[]
}

type Measured = BenchmarkRun & { summary: BenchmarkSummary }

const WIDTH = 1440
const HEIGHT = 810
const MARGIN = 52
const COLORS = ['#ff84ad', '#6394ff', '#ffc46b']
const FONT = 'Archivo, system-ui, sans-serif'

async function image(src: string): Promise<HTMLImageElement> {
  const element = new Image()
  element.src = src
  await element.decode()
  return element
}

/** A fixed 16:9 picture: the runs on the left, a chart of their frame rates on the right. */
export async function renderReport(
  runs: readonly Measured[],
  locale: ReportLocale,
): Promise<{ blob: Blob; canvas: HTMLCanvasElement }> {
  const [mandy, virage] = await Promise.all([
    image(mandyLogo),
    image(virageIcon),
    document.fonts.load(`900 32px ${FONT}`),
  ])
  const canvas = document.createElement('canvas')
  const context = canvas.getContext('2d')
  if (!context) throw new Error('Canvas 2D is unavailable')
  canvas.width = WIDTH * 2
  canvas.height = HEIGHT * 2
  context.scale(2, 2)
  const ctx = context

  function text(
    value: string,
    x: number,
    y: number,
    font: string,
    color: string,
    stretch: CanvasFontStretch = 'normal',
  ): void {
    ctx.font = font
    ctx.fontStretch = stretch
    ctx.fillStyle = color
    ctx.fillText(value, x, y)
  }

  /** Breaks the items into lines that fit; never cuts a value. */
  function wrap(items: string[], font: string, width: number): string[] {
    ctx.font = font
    ctx.fontStretch = 'normal'
    const lines: string[] = []
    let current = ''
    for (const item of items) {
      const next = current ? current + '  ·  ' + item : item
      if (current && ctx.measureText(next).width > width) {
        lines.push(current)
        current = item
      } else current = next
    }
    if (current) lines.push(current)
    return lines
  }

  const background = ctx.createLinearGradient(0, 0, WIDTH, HEIGHT)
  background.addColorStop(0, '#25152e')
  background.addColorStop(1, '#100e16')
  ctx.fillStyle = background
  ctx.fillRect(0, 0, WIDTH, HEIGHT)
  const accent = ctx.createLinearGradient(0, 0, WIDTH, 0)
  accent.addColorStop(0, '#6394ff')
  accent.addColorStop(0.52, '#f9488c')
  accent.addColorStop(1, '#ff997c')
  ctx.fillStyle = accent
  ctx.fillRect(0, 0, WIDTH, 6)

  // Header: Mandy's logo and word mark, then the title.
  const logoHeight = 78
  const logoWidth = (logoHeight * mandy.width) / mandy.height
  ctx.drawImage(mandy, MARGIN - 6, 28, logoWidth, logoHeight)
  const headX = MARGIN + logoWidth + 8
  text('MANDY', headX, 62, `900 30px ${FONT}`, '#fff7fa', 'expanded')
  text('Benchmark report', headX, 98, `600 24px ${FONT}`, '#c4b8cb')

  // Run cards on the left.
  const cardsWidth = 700
  const top = 136
  const bottom = HEIGHT - 92
  const gap = 14
  const cardHeight = (bottom - top - gap * (runs.length - 1)) / Math.max(runs.length, 1)
  runs.forEach((run, index) => {
    const color = COLORS[index] ?? '#fff7fa'
    const y = top + index * (cardHeight + gap)
    ctx.fillStyle = '#211b2a'
    ctx.beginPath()
    ctx.roundRect(MARGIN, y, cardsWidth, cardHeight, 16)
    ctx.fill()
    ctx.fillStyle = color
    ctx.fillRect(MARGIN, y + 16, 5, cardHeight - 32)
    const x = MARGIN + 26
    const inner = cardsWidth - 52
    text(locale.name(run), x, y + 34, `700 21px ${FONT}`, '#fff7fa')
    const { fps_mean: fps, frametime_p95_ms: p95, frametime_p99_ms: p99 } = run.summary
    text(`${locale.number(fps)} FPS`, x, y + 74, `800 32px ${FONT}`, color)
    text(`P95  ${p95 === null ? '—' : locale.number(p95)} ms`, x + 260, y + 72, `600 18px ${FONT}`, '#fff7fa')
    text(`P99  ${p99 === null ? '—' : locale.number(p99)} ms`, x + 450, y + 72, `600 18px ${FONT}`, '#fff7fa')
    const meta = [
      `Mandy ${versionName(run.mandy)}`,
      `VIrage ${run.virage}`,
      ...(run.adapter ? [run.adapter.split(' (')[0]!] : []),
    ]
    // Shrink the type until the settings and versions fit the card: nothing is cut.
    let size = 16
    let settings: string[] = []
    let about: string[] = []
    for (; size > 11; size--) {
      settings = wrap(locale.settings(run), `${size}px ${FONT}`, inner)
      about = wrap(meta, `${size - 1}px ${FONT}`, inner)
      if (100 + (settings.length + about.length) * (size + 6) <= cardHeight - 8) break
    }
    let line = y + 104
    for (const value of settings) {
      text(value, x, line, `${size}px ${FONT}`, '#e4dbe8')
      line += size + 6
    }
    for (const value of about) {
      text(value, x, line, `${size - 1}px ${FONT}`, '#c4b8cb')
      line += size + 6
    }
  })

  // The chart on the right: one group per measure, one bar per run, all in frames a second.
  const chartX = MARGIN + cardsWidth + 40
  const chartWidth = WIDTH - MARGIN - chartX
  ctx.fillStyle = '#1b1623'
  ctx.beginPath()
  ctx.roundRect(chartX, top, chartWidth, bottom - top, 16)
  ctx.fill()
  const values = runs.map((run) => [
    run.summary.fps_mean,
    // No bar where a run left no frame times behind.
    run.summary.frametime_p95_ms ? 1000 / run.summary.frametime_p95_ms : 0,
    run.summary.frametime_p99_ms ? 1000 / run.summary.frametime_p99_ms : 0,
  ])
  const peak = Math.max(...values.flat(), 1)
  const step = peak > 200 ? 50 : peak > 80 ? 20 : 10
  const scale = Math.ceil(peak / step) * step
  const plotX = chartX + 58
  const plotTop = top + 48
  const plotBottom = bottom - 56
  const plotWidth = chartWidth - 82
  ctx.textAlign = 'right'
  for (let tick = 0; tick <= scale; tick += step) {
    const y = plotBottom - ((plotBottom - plotTop) * tick) / scale
    ctx.fillStyle = 'rgb(255 255 255 / 0.07)'
    ctx.fillRect(plotX, y, plotWidth, 1)
    text(String(tick), plotX - 10, y + 5, `13px ${FONT}`, '#8f8499')
  }
  ctx.textAlign = 'left'
  text('FPS', chartX + 20, top + 28, `700 14px ${FONT}`, '#c4b8cb')
  const groupWidth = plotWidth / 3
  const barWidth = Math.min(54, (groupWidth - 36) / runs.length)
  locale.metrics.forEach((label, group) => {
    const groupX = plotX + group * groupWidth + (groupWidth - barWidth * runs.length - 6 * (runs.length - 1)) / 2
    ctx.textAlign = 'center'
    values.forEach((row, index) => {
      const value = row[group] ?? 0
      if (!value) return
      const height = ((plotBottom - plotTop) * value) / scale
      const x = groupX + index * (barWidth + 6)
      ctx.fillStyle = COLORS[index] ?? '#fff7fa'
      ctx.beginPath()
      ctx.roundRect(x, plotBottom - height, barWidth, height, [6, 6, 0, 0])
      ctx.fill()
      text(
        locale.number(Math.round(value * 10) / 10),
        x + barWidth / 2,
        plotBottom - height - 8,
        `700 13px ${FONT}`,
        '#fff7fa',
      )
    })
    text(label, plotX + group * groupWidth + groupWidth / 2, plotBottom + 28, `600 14px ${FONT}`, '#e4dbe8')
    ctx.textAlign = 'left'
  })

  // Footer: VIrage's icon, then the credit and its link.
  const iconSize = 44
  ctx.drawImage(virage, MARGIN, HEIGHT - 72, iconSize, iconSize)
  const footX = MARGIN + iconSize + 14
  text('Powered by VIrage  ·  The VIrage Team  ·  GPLv3+', footX, HEIGHT - 52, `700 16px ${FONT}`, '#e4dbe8')
  text('https://github.com/VIrage-bench/VIrage', footX, HEIGHT - 30, `15px ${FONT}`, '#ff84ad')

  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => (blob ? resolve({ blob, canvas }) : reject(new Error('PNG encoding failed'))), 'image/png')
  })
}
