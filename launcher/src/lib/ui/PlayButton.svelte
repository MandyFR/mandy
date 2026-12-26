<script lang="ts" module>
  /** The button's box and its cut corners, in px. */
  export interface PlayShape {
    w: number
    h: number
    cut: number
  }
  /** On the PLAY page, and on the bar at the foot of the others (the tokens --play-* and --playbar-play-*). */
  export const FULL: PlayShape = { w: 320, h: 76, cut: 16 }
  export const COMPACT: PlayShape = { w: 226, h: 48, cut: 12 }

  const round = (n: number): number => +n.toFixed(2)
  const fine = (n: number): number => +n.toFixed(3)

  type Point = [number, number]

  /**
   * The corners of shape "Cut" (320 x 76 on PLAY, top-left and bottom-right corners cut) inset by `i` px, in the order
   * its outline runs: from the end of the top-left cut, clockwise (INVENTORY 3.1).
   */
  function cutCorners(i: number, { w, h, cut }: PlayShape): [Point, Point, Point, Point, Point, Point] {
    const c = round(cut - i * (2 - Math.SQRT2))
    return [
      [round(i + c), i],
      [w - i, i],
      [w - i, round(h - i - c)],
      [round(w - i - c), h - i],
      [i, h - i],
      [i, round(i + c)],
    ]
  }

  /** The outline of shape "Cut" inset by `i` px. */
  export function cutPath(i: number, shape: PlayShape = FULL): string {
    const [a, b, c, d, e, f] = cutCorners(i, shape)
    return `M${a[0]},${a[1]} H${b[0]} V${c[1]} L${d[0]},${d[1]} H${e[0]} V${f[1]} Z`
  }

  export interface RingSide {
    /** Where the side starts. */
    x: number
    y: number
    /** Its direction in degrees (0 right, 90 down). */
    angle: number
    length: number
    /** How far along the outline it starts, from the outline's first point. */
    from: number
    /**
     * Where the dash shows on this side: `margin` px either side of it, cut on the bisectors of its two corners, so the
     * bands of neighbouring sides meet without a gap or an overlap. [start outside, end outside, end inside, start
     * inside].
     */
    band: Point[]
  }

  /** The sides of the outline of shape "Cut" inset by `i` px, in the order it runs. */
  export function ringSides(i: number, margin: number, shape: PlayShape = FULL): RingSide[] {
    const corners = cutCorners(i, shape)
    const sides = corners.map((p, k) => {
      const q = corners[(k + 1) % corners.length] ?? p
      const length = Math.hypot(q[0] - p[0], q[1] - p[1])
      const dir: Point = [(q[0] - p[0]) / length, (q[1] - p[1]) / length]
      // The outline runs clockwise on screen (y down): outwards is the direction turned a quarter to the left.
      return { p, q, length, dir, out: [dir[1], -dir[0]] as Point }
    })
    /** At the corner from side a into side b: the point 1 px out from both sides, on the corner's bisector. */
    const miter = (a: { out: Point }, b: { out: Point }): Point => {
      const k = 1 + a.out[0] * b.out[0] + a.out[1] * b.out[1]
      return [(a.out[0] + b.out[0]) / k, (a.out[1] + b.out[1]) / k]
    }
    const offset = (p: Point, m: Point, d: number): Point => [round(p[0] + m[0] * d), round(p[1] + m[1] * d)]
    let from = 0
    return sides.map((side, k) => {
      const prev = sides[(k + sides.length - 1) % sides.length] ?? side
      const next = sides[(k + 1) % sides.length] ?? side
      const start = miter(prev, side)
      const end = miter(side, next)
      const out: RingSide = {
        x: side.p[0],
        y: side.p[1],
        angle: round((Math.atan2(side.dir[1], side.dir[0]) * 180) / Math.PI),
        length: side.length,
        from,
        band: [
          offset(side.p, start, margin),
          offset(side.q, end, margin),
          offset(side.q, end, -margin),
          offset(side.p, start, -margin),
        ],
      }
      from += side.length
      return out
    })
  }

  /** The ring: the outline's stroke, 1.5 px wide, centred 0.75 px inside the button's edge. */
  const RING_INSET = 0.75
  const RING_STROKE = 1.5
  /** How far either side of the outline the dash and its glow show. */
  const RUN_REACH = 14

  /**
   * The frame a side's dash moves in: x is the length along the outline from its first point, y the depth into the
   * button from its edge. On a straight side the edge is on whole pixels, so the dash's layer is drawn without a
   * sub-pixel shift across it and its stroke stays as crisp as the outline's.
   */
  function trackFrame(side: RingSide): string {
    const a = (side.angle * Math.PI) / 180
    const x = round(side.x + RING_INSET * Math.sin(a))
    const y = round(side.y - RING_INSET * Math.cos(a))
    return `translate(${x} ${y}) rotate(${side.angle}) translate(${-fine(side.from)} 0)`
  }
</script>

<script lang="ts">
  import { tick } from 'svelte'
  import { t, type MessageId } from '../i18n/index.svelte'
  import type { PlayScreen } from '../state/playScreen'

  let {
    screen,
    progress,
    disabled = false,
    compact = false,
    native = false,
    onplay,
    onstop,
  }: {
    screen: PlayScreen
    /** 0..1 while compiling, else null (a compile without a known progress is null too). */
    progress: number | null
    disabled?: boolean
    /** The smaller one, for the bar at the foot of the other pages. */
    compact?: boolean
    /** The native engine is the one it starts: its own light round the button, and its colours. */
    native?: boolean
    onplay: () => void
    onstop: () => void
  } = $props()

  const uid = $props.id()

  const shape = $derived(compact ? COMPACT : FULL)
  const sides = $derived(ringSides(RING_INSET, RUN_REACH, shape))
  const lap = $derived(sides.reduce((sum, side) => sum + side.length, 0))
  /** The mockup's dash: 7 % of the outline (`stroke-dasharray: 7 93` on `pathLength="100"`). */
  const dash = $derived(round(0.07 * lap))

  // Written out in full so that `pnpm i18n` sees every id.
  const LABEL: Record<PlayScreen, MessageId> = {
    'first-run': 'play.button.first_run',
    'update-ready': 'play.button.update_ready',
    ready: 'play.button.ready',
    'first-start': 'play.button.first_start',
    'new-driver': 'play.button.new_driver',
    'may-compile': 'play.button.may_compile',
    'compiling-shaders': 'play.button.compiling_shaders',
    'compiling-pipelines': 'play.button.compiling_pipelines',
    starting: 'play.button.starting',
    playing: 'play.button.playing',
    stopping: 'play.button.stopping',
    failed: 'play.button.failed',
  }

  const compiling = $derived(screen === 'compiling-shaders' || screen === 'compiling-pipelines')
  /** What a click stops: the compile, the start, the game. */
  const stops = $derived(compiling || screen === 'starting' || screen === 'playing')
  const idle = $derived(!stops && screen !== 'stopping')
  const isDisabled = $derived(disabled || screen === 'first-run' || screen === 'stopping')
  /** The ring highlight and the hover wipe belong to a button that can start the game. */
  const inviting = $derived(idle && !isDisabled)

  const fraction = $derived(compiling && progress !== null ? Math.min(1, Math.max(0, progress)) : 0)
  const percent = $derived(Math.round(fraction * 100))

  const label = $derived(compiling && progress === null ? t('ui.play.compiling') : t(LABEL[screen], { pct: percent }))
  /** The widest text the label takes on this screen: a compile's at 100 %, so the size does not change as it grows. */
  const widest = $derived(compiling && progress !== null ? t(LABEL[screen], { pct: 100 }) : label)

  let lbl: HTMLElement | undefined = $state()
  let sizer: HTMLElement | undefined = $state()
  let arrow: SVGSVGElement | undefined = $state()
  /** The share of the full size the label is drawn at (1: it has room); set by `fitLabel`. */
  let labelFit = $state(1)

  /**
   * The label stays inside the button's padding: wider than its room ("COMPILATION 100 %" is), it is scaled down. The
   * widest text is measured (in the hidden copy), once per text, never per frame.
   */
  function fitLabel(): void {
    if (!lbl || !sizer) return
    const style = getComputedStyle(lbl)
    const padding = (parseFloat(style.paddingLeft) || 0) + (parseFloat(style.paddingRight) || 0)
    const room = lbl.clientWidth - padding - (arrow ? parseFloat(getComputedStyle(arrow).width) || 0 : 0)
    const natural = sizer.offsetWidth
    // offsetWidth is rounded: one pixel more keeps the scaled label inside.
    labelFit = room > 0 && natural > room ? Math.floor((room / (natural + 1)) * 1000) / 1000 : 1
  }

  $effect(() => {
    void widest
    void idle
    // The copy holds the new text only once this update is applied.
    void tick().then(fitLabel)
  })

  $effect(() => {
    // The fonts arrive after the first layout and change the label's width.
    if (typeof document.fonts?.ready?.then === 'function') void document.fonts.ready.then(fitLabel)
  })

  const ring = $derived(cutPath(RING_INSET, shape))
  const coreClip = $derived(`path("${cutPath(1.5, shape)}")`)
  const fillClip = $derived(`path("${cutPath(0, shape)}")`)
  const gradId = `${uid}-edge`
  const bandId = (k: number): string => `${uid}-band-${k}`

  /** The system's usual double-click time: a stop this soon after the start press is that press's second click. */
  const DOUBLE_CLICK_MS = 500
  let playedAt = -Infinity

  function onclick(): void {
    if (!stops) {
      playedAt = performance.now()
      onplay()
    } else if (performance.now() - playedAt >= DOUBLE_CLICK_MS) onstop()
  }
</script>

<button
  type="button"
  class="play"
  class:compact
  class:native
  class:idle
  class:busy={compiling || screen === 'starting'}
  class:playing={screen === 'playing'}
  data-screen={screen}
  disabled={isDisabled}
  style:--p={fraction}
  {onclick}
>
  {#if native}<span class="halo loop" aria-hidden="true"></span>{/if}
  <span class="sh core" style:clip-path={coreClip}></span>
  <span class="sh fillw" style:clip-path={fillClip}>
    <span class="fill" class:loop={screen === 'starting'} class:full={screen === 'starting'}></span>
  </span>
  <!-- Decoration: a button's children are presentational, so the percentage is in the button's name (the label). -->
  <svg class="ring" viewBox="0 0 {shape.w} {shape.h}" aria-hidden="true">
    <defs>
      <linearGradient id={gradId} gradientUnits="userSpaceOnUse" x1="0" y1="8" x2={shape.w} y2={shape.h - 8}>
        <stop offset="0" style="stop-color: var(--pg-0)" />
        <stop offset=".18" style="stop-color: var(--pg-1)" />
        <stop offset=".36" style="stop-color: var(--pg-2)" />
        <stop offset=".55" style="stop-color: var(--pg-3)" />
        <stop offset=".73" style="stop-color: var(--pg-4)" />
        <stop offset=".9" style="stop-color: var(--pg-5)" />
        <stop offset="1" style="stop-color: var(--pg-6)" />
      </linearGradient>
    </defs>
    <path class="edge" d={ring} stroke="url(#{gradId})" />
    {#if inviting}
      <defs>
        {#each sides as side, k (k)}
          <clipPath id={bandId(k)} clipPathUnits="userSpaceOnUse">
            <polygon points={side.band.map((p) => p.join(',')).join(' ')} />
          </clipPath>
        {/each}
      </defs>
      <!-- One copy of the dash per side, moved along that side and cut to its band (trackFrame, ringSides). -->
      <g class="run loop" style:--ring-lap="{round(lap)}px">
        {#each sides as side, k (k)}
          <g clip-path="url(#{bandId(k)})">
            <g transform={trackFrame(side)}>
              <g class="track loop">
                <rect class="dash" x="0" y="0" width={dash} height={RING_STROKE} />
                {#if k === 0}
                  <!-- Where the run ends, the dash crosses the outline's first point back onto the first side. -->
                  <rect class="dash" x={-round(lap)} y="0" width={dash} height={RING_STROKE} />
                {/if}
              </g>
            </g>
          </g>
        {/each}
      </g>
    {/if}
  </svg>
  <span class="lbl" bind:this={lbl}>
    <span class="t tnum" style:--label-fit={labelFit === 1 ? null : labelFit}>{label}</span>
    <!-- The widest text, measured for the fit: drawn by ::after (not in the button's text), never seen or read. -->
    <span class="t tnum sizer" aria-hidden="true" data-text={widest} bind:this={sizer}></span>
    {#if idle}
      <svg class="arrow" viewBox="0 0 26 26" aria-hidden="true" bind:this={arrow}>
        <path d="M4 13h17M14 6l7 7-7 7" />
      </svg>
    {/if}
  </span>
</button>

<style>
  .play {
    --p: 0;
    position: relative;
    display: block;
    width: var(--play-w);
    height: var(--play-h);
    isolation: isolate;
    color: var(--play-ink);
    transition:
      transform var(--dur-play-press) var(--ease-out),
      filter var(--dur-play-filter) ease,
      opacity var(--dur-play-opacity) ease;
  }
  .play.compact {
    width: var(--playbar-play-w);
    height: var(--playbar-play-h);
  }
  .play:active:not(:disabled) {
    transform: scale(0.975);
  }
  .play:disabled {
    cursor: default;
    opacity: 0.45;
  }
  .play.native {
    --grad: var(--native-grad);
    --pg-0: var(--native-a);
    --pg-1: var(--native-a);
    --pg-2: var(--native-b);
    --pg-3: var(--native-b);
    --pg-4: var(--native-b);
    --pg-5: var(--native-c);
    --pg-6: var(--native-c);
  }
  .halo {
    position: absolute;
    inset: -6px -8px;
    z-index: -1;
    pointer-events: none;
    background: var(--native-grad);
    filter: blur(22px);
    opacity: 0.6;
    will-change: opacity, transform;
  }
  .compact .halo {
    inset: -2px -4px;
    filter: blur(14px);
  }
  :where(.halo.loop) {
    animation: loop-native-halo 3.6s ease-in-out infinite alternate;
  }
  @keyframes loop-native-halo {
    0% {
      opacity: 0.4;
      transform: scale(0.98);
    }
    100% {
      opacity: 0.8;
      transform: scale(1.05);
    }
  }
  .sh {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .core {
    background: var(--surface-play-core);
  }
  /* The scene is behind it on PLAY; the bar of the other pages is nearly opaque. */
  .play:not(.compact) .core {
    backdrop-filter: var(--blur-play-core);
  }
  .fill {
    position: absolute;
    inset: 0;
    background: var(--grad);
    clip-path: inset(0 100% 0 0);
    transition: clip-path var(--dur-play-fill) var(--ease-out);
  }
  .play.idle:not(:disabled):hover .fill {
    clip-path: inset(0 0 0 0);
  }
  .play.idle:not(:disabled):hover {
    filter: drop-shadow(0 12px 26px var(--play-hover-shadow));
  }
  .play.busy .fill {
    clip-path: inset(0 calc((1 - var(--p)) * 100%) 0 0);
    transition: clip-path var(--dur-play-fill-prep) linear;
  }
  .play.busy .fill.full {
    clip-path: inset(0 0 0 0);
    opacity: 0.55;
  }
  /* Zero specificity (:where): the motion rules of base.css on .loop (paused, reduced motion) always win. */
  :where(.fill.loop) {
    animation: loop-breathe var(--dur-breathe) ease-in-out infinite;
  }

  .ring {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    pointer-events: none;
    z-index: 2;
  }
  .ring path {
    fill: none;
    stroke-width: 1.5;
  }
  .edge {
    transition: opacity var(--dur-play-opacity) ease;
  }
  .play.playing .edge {
    opacity: 0.45;
  }
  /*
   * The travelling highlight, the mockup's: a glowing white dash that runs once round the whole outline per cycle,
   * from its first point, clockwise; 38 % of 8 s moving, ease-io, first run after 2 s. The mockup animated
   * stroke-dashoffset, which repaints every frame. Here every side moves its own copy of the dash along its x axis
   * (the length along the outline) by one lap, with transform only, and cuts it to its band: all copies move as one,
   * so the dash bends round each corner. The glow is drawn once with the dash and moves with it.
   */
  .run {
    opacity: 0;
  }
  :where(.run.loop) {
    animation: loop-ring-run var(--dur-ring-run) var(--ease-io) var(--dur-ring-run-delay) infinite;
  }
  :where(.run .track.loop) {
    animation: loop-ring-lap var(--dur-ring-run) var(--ease-io) var(--dur-ring-run-delay) infinite;
  }
  .dash {
    fill: var(--white);
    filter: var(--play-run-glow);
  }
  @keyframes loop-ring-run {
    0% {
      opacity: 0;
    }
    4% {
      opacity: 1;
    }
    34% {
      opacity: 1;
    }
    38% {
      opacity: 0;
    }
    100% {
      opacity: 0;
    }
  }
  @keyframes loop-ring-lap {
    0% {
      transform: translateX(0);
    }
    38% {
      transform: translateX(var(--ring-lap));
    }
    100% {
      transform: translateX(var(--ring-lap));
    }
  }

  .lbl {
    position: relative;
    z-index: 3;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 30px 0 34px;
  }
  .t {
    font-size: calc(var(--fs-play-label) * var(--label-fit, 1));
    font-weight: var(--fw-heavy);
    font-stretch: var(--stretch-wide);
    letter-spacing: var(--tracking-play-label);
    white-space: nowrap;
  }
  .play.busy .t {
    font-size: calc(var(--fs-play-label-busy) * var(--label-fit, 1));
    letter-spacing: var(--tracking-play-label-busy);
  }
  .compact .lbl {
    padding: 0 22px 0 26px;
  }
  .compact .t {
    font-size: calc(var(--fs-playbar-label) * var(--label-fit, 1));
  }
  .play.compact.busy .t {
    font-size: calc(var(--fs-playbar-label-busy) * var(--label-fit, 1));
  }
  /* Out of the row (the label and the arrow keep their places), unseen; its width is the widest text's. */
  .sizer {
    position: absolute;
    left: 0;
    top: 0;
    visibility: hidden;
    pointer-events: none;
  }
  .sizer::after {
    content: attr(data-text);
  }
  .arrow {
    width: 26px;
    height: 26px;
    stroke: currentColor;
    fill: none;
    stroke-width: 2;
    transition: transform var(--dur-arrow) var(--ease-out);
  }
  .compact .arrow {
    width: 20px;
    height: 20px;
    stroke-width: 2.2;
  }
  .play:not(:disabled):hover .arrow {
    transform: translateX(5px);
  }
</style>
