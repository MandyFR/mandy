<script module lang="ts">
  /** A row is one line at a fixed height (the mockup's 12 px / 1.65 text and 1 px of padding, rounded up). */
  export const ROW_HEIGHT = 22
  /** Rows drawn beyond the view on each side, so a quick scroll does not show blanks. */
  export const OVERSCAN = 8
  /** Nearer than this to the bottom counts as being at the bottom. */
  export const FOLLOW_SLACK = 30
  /** Space above the first row and below the last one. */
  const PAD = 10
  /** The `lin` entrance lasts this long (`--dur-console-line`). */
  const ENTRANCE_MS = 420
</script>

<script lang="ts">
  import { untrack } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import Button from '../../lib/ui/Button.svelte'
  import type { ConsoleLine, LogCategory } from '../../lib/state/logBuffer'
  import { visibleRange } from '../../lib/ui/virtual'
  import { clock } from '../../lib/util'

  let {
    lines,
    follow,
    animate,
    filter,
  }: {
    /** The lines to show, oldest first. */
    lines: ConsoleLine[]
    /** Keep the view at the newest line. */
    follow: boolean
    /** New rows get the entrance (the motion budget allows animation). */
    animate: boolean
    /** Changes whenever the list is a different one, not the same one grown (the filter). */
    filter: string
  } = $props()

  let box = $state<HTMLDivElement>()
  let scrollTop = $state(0)
  let viewport = $state(0)
  /** The view sat at the bottom as of the last scroll or change: only then does an append follow. */
  let atBottom = $state(true)
  /** Rows with an id above this arrived in the last change and play the entrance (ids only grow). */
  let freshAbove = $state(Infinity)

  /** "Jump to latest" was pressed and the smooth scroll has not arrived (or been taken over by the player) yet. */
  let jumping = false

  let lastFilter: string | null = null
  let initial = true
  let lastId = 0
  let freshTimer: ReturnType<typeof setTimeout> | null = null

  const total = $derived(lines.length * ROW_HEIGHT + 2 * PAD)
  const range = $derived(visibleRange(Math.max(0, scrollTop - PAD), viewport, ROW_HEIGHT, lines.length, OVERSCAN))
  const shown = $derived(lines.slice(range.start, range.end))

  const SOURCE = {
    launcher: 'console.source.launcher',
    game: 'console.source.game',
    shaders: 'console.source.game',
    errors: 'console.source.error',
  } as const satisfies Record<LogCategory, 'console.source.launcher' | 'console.source.game' | 'console.source.error'>

  const TONE: Record<LogCategory, string> = { launcher: 'sys', game: 'game', shaders: 'game', errors: 'err' }

  /** Reads the scroll box (the browser's own numbers) and whether it sits within reach of the bottom. */
  function measure(): void {
    if (!box) return
    scrollTop = box.scrollTop
    viewport = box.clientHeight
    atBottom = total - scrollTop - viewport < FOLLOW_SLACK
    if (atBottom) jumping = false
  }

  /** The largest scrollTop: the whole list minus what the box shows. */
  const bottom = (): number => Math.max(0, total - (box?.clientHeight ?? 0))

  function toEnd(): void {
    if (!box) return
    box.scrollTop = bottom()
    measure()
  }

  function jump(): void {
    jumping = true
    box?.scrollTo({ top: bottom(), behavior: animate ? 'smooth' : 'auto' })
  }

  /** The player took the scroll (wheel, finger, keys, the bar): a jump in progress is theirs to stop. */
  function takeOver(): void {
    jumping = false
  }

  function markFresh(changed: boolean): void {
    const tail = lines.at(-1)?.id ?? 0
    if (freshTimer) clearTimeout(freshTimer)
    freshTimer = null
    if (animate && !changed && tail > lastId) {
      freshAbove = lastId
      freshTimer = setTimeout(() => {
        freshTimer = null
        freshAbove = Infinity
      }, ENTRANCE_MS)
    } else {
      freshAbove = Infinity
    }
    lastId = tail
  }

  // The list changed (lines came or went, or another filter was picked): follow it, or keep the place.
  $effect(() => {
    void lines
    void follow
    const changed = filter !== untrack(() => lastFilter)
    untrack(() => {
      lastFilter = filter
      const first = initial
      initial = false
      const stuck = atBottom
      markFresh(changed || first)
      if (follow && (stuck || changed || first)) toEnd()
      else {
        measure()
        // The end moved while the jump was on its way: aim at the new one.
        if (jumping) jump()
      }
    })
  })

  $effect(() => {
    if (!box) return
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => measure())
    observer.observe(box)
    return () => observer.disconnect()
  })

  $effect(() => () => {
    if (freshTimer) clearTimeout(freshTimer)
  })
</script>

<div class="wrap">
  <!-- A scroll box has to take the focus, or the keyboard cannot scroll it; its listeners only watch who scrolls. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="log"
    role="log"
    aria-label={t('console.log_label')}
    aria-live="off"
    tabindex="0"
    bind:this={box}
    data-testid="console-log"
    onscroll={measure}
    onwheel={takeOver}
    ontouchstart={takeOver}
    onpointerdown={takeOver}
    onkeydown={takeOver}
  >
    <div class="content" style:padding-block="{PAD}px">
      {#if lines.length === 0}
        <div class="empty">{t('console.empty')}</div>
      {:else}
        <div class="spacer" style:height="{range.start * ROW_HEIGHT}px"></div>
        {#each shown as line (line.id)}
          <div
            class="lr {TONE[line.category]}"
            class:new={line.id > freshAbove}
            style:height="{ROW_HEIGHT}px"
            data-testid="log-row"
          >
            <span class="ts">{clock(line.at)}</span>
            <span class="src">{t(SOURCE[line.category])}</span>
            <span class="text">{line.text}</span>
          </div>
        {/each}
        <div class="spacer" style:height="{(lines.length - range.end) * ROW_HEIGHT}px"></div>
      {/if}
    </div>
  </div>
  {#if !atBottom && lines.length > 0}
    <div class="jump" class:in={animate}>
      <Button variant="primary" small onclick={jump}>{t('console.jump')}</Button>
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--console-log-top);
    bottom: var(--page-content-bottom);
  }
  .log {
    position: absolute;
    inset: 0;
    overflow: auto;
    background: var(--panel);
    backdrop-filter: blur(12px);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
    font: var(--fs-log) / var(--lh-log) var(--font-mono);
  }
  .log:focus {
    outline: none;
  }
  .log:focus-visible {
    outline: var(--focus-ring);
    outline-offset: var(--focus-offset);
  }
  .log::-webkit-scrollbar {
    width: 8px;
    height: 8px;
  }
  .log::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: 4px;
  }
  .content {
    min-width: 100%;
    width: max-content;
  }
  .lr {
    display: grid;
    grid-template-columns: 74px 58px 1fr;
    gap: 10px;
    padding: 1px 18px;
    color: var(--log-ink);
    white-space: pre;
  }
  .lr:hover {
    background: var(--ui-row-hover);
  }
  .ts {
    color: var(--sub);
  }
  .src {
    font: var(--fw-label) var(--fs-source) / var(--lh-source) var(--font-sans);
    letter-spacing: var(--tracking-source);
    text-transform: uppercase;
    color: var(--sub);
  }
  .sys {
    color: var(--mute);
  }
  .sys .src {
    color: var(--src-sys);
  }
  .err {
    color: var(--warn);
  }
  .err .src {
    color: var(--warn);
  }
  .game .src {
    color: var(--ok);
  }
  .new {
    animation: lin var(--dur-console-line) var(--ease-out) both;
  }
  @keyframes lin {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }
  .empty {
    padding: 60px 24px;
    text-align: center;
    font: 13px var(--font-sans);
    color: var(--sub);
  }
  .jump {
    position: absolute;
    left: 50%;
    bottom: 16px;
    z-index: 6;
    transform: translateX(-50%);
    border-radius: var(--r-button);
    box-shadow: var(--shadow-jump);
  }
  .jump.in {
    animation: jump-in 300ms var(--ease-out) both;
  }
  @keyframes jump-in {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
  }
</style>
