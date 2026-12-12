<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { i18n } from '../../lib/i18n/index.svelte'
  import {
    EASE_IO,
    EASE_OUT,
    NOT_COLLAPSE_MS,
    WORD_RISE_DELAY_MS,
    WORD_RISE_MS,
    WORD_RISE_STEP_MS,
    canAnimate,
    type PanelPhase,
  } from './motion'

  let {
    text,
    notOpacity = 1,
    animate,
    phase,
  }: {
    /** The headline, already in the language; a word that starts with "(" is drawn outlined. */
    text: string
    /** The opacity of the outlined word: it fades while the shaders compile. */
    notOpacity?: number
    /** Motion may run: words rise, "(Not)" collapses. Off, every change is instant. */
    animate: boolean
    /** The intro hides the page (`wait`): the words rise once it shows (`enter`). */
    phase: PanelPhase
  } = $props()

  // What is on screen follows `text`, except while "(Not)" collapses away (then it still shows the old words).
  // svelte-ignore state_referenced_locally
  let shown = $state(text)
  let heading: HTMLHeadingElement | undefined = $state()
  // A rise of the words is waiting for the next paint (decided when the text changed, or at the start).
  // svelte-ignore state_referenced_locally
  let needsRise = animate
  let swap = 0
  /** The collapse under way, so a newer change can cancel it (its `forwards` fill would keep "(Not)" collapsed). */
  let collapsing: Animation | null = null
  /**
   * The text a "(Not)" collapse ended on with the same words: it keeps the size the line had (a scaled "(Nicht) bereit"
   * would otherwise jump 6 % larger the moment "(Nicht)" is gone). The next text is measured again.
   */
  let keepFitFor: string | null = null
  /** The text last seen, and whether motion was on while it stood: a game that starts turns motion off at once. */
  // svelte-ignore state_referenced_locally
  let seen = { text, motion: animate }

  const words = $derived(shown.split(' '))

  /** "(Not) ready" and "Ready" differ by the outlined word only. */
  const dropsNot = (from: string, to: string): boolean =>
    /^\(/.test(from) && from.replace(/^\([^)]*\) /, '').toLowerCase() === to.toLowerCase()

  function change(next: string, motion: boolean): void {
    const mine = ++swap
    collapsing?.cancel()
    collapsing = null
    if (next === shown) return
    const not = heading?.querySelector<HTMLElement>('.w.not')
    // "(Not)" leaves before whatever comes next: the word before "Ready", or the game's own word ("Playing").
    if (motion && canAnimate(not) && /^\(/.test(shown) && !/^\(/.test(next)) {
      const rises = !dropsNot(shown, next)
      const done = not.animate(
        [
          {
            maxWidth: `${not.offsetWidth}px`,
            opacity: getComputedStyle(not).opacity,
            marginRight: '0em',
            transform: 'none',
          },
          { maxWidth: '0px', opacity: 0, marginRight: '-.28em', transform: 'translateY(-30%)' },
        ],
        { duration: NOT_COLLAPSE_MS, easing: EASE_IO, fill: 'forwards' },
      )
      collapsing = done
      void done.finished.then(
        () => {
          if (mine !== swap) return
          collapsing = null
          // The collapse itself plays to its end; the words rise only if motion is still on (a game that started
          // turns it off while the collapse runs).
          needsRise = rises && untrack(() => animate)
          keepFitFor = rises ? null : next
          shown = next
        },
        // cancel() rejects `finished` with an AbortError: the newer change took over, nothing is left to do.
        () => {},
      )
      return
    }
    needsRise = motion
    shown = next
  }

  $effect(() => {
    const next = text
    const now = animate
    untrack(() => {
      // A text that changes together with the motion setting is judged by the setting it had a moment before.
      const motion = next === seen.text ? now : now || seen.motion
      seen = { text: next, motion: now }
      change(next, motion)
    })
  })

  function rise(): void {
    if (!heading) return
    heading.querySelectorAll('.w > span').forEach((word, i) => {
      if (!canAnimate(word)) return
      word.animate([{ transform: 'translateY(110%)' }, { transform: 'none' }], {
        duration: WORD_RISE_MS,
        delay: WORD_RISE_DELAY_MS + i * WORD_RISE_STEP_MS,
        easing: EASE_OUT,
        fill: 'backwards',
      })
    })
  }

  $effect(() => {
    void shown
    if (phase === 'wait' || phase === 'unknown') {
      needsRise ||= untrack(() => animate)
      return
    }
    if (needsRise) {
      needsRise = false
      untrack(rise)
    }
  })

  /**
   * The headline stays on one line: wider than its column (a long word, or two words in some languages), it is scaled
   * down to the column through --fit (a share of the full size). Measured once per text, never per frame.
   */
  function fit(): void {
    if (!heading) return
    heading.style.removeProperty('--fit')
    const column = heading.parentElement?.clientWidth ?? 0
    const natural = heading.scrollWidth
    // scrollWidth is rounded: one pixel more keeps the scaled line inside the column.
    if (column > 0 && natural > column) {
      heading.style.setProperty('--fit', String(Math.floor((column / (natural + 1)) * 1000) / 1000))
    }
  }

  $effect(() => {
    const text = shown
    void i18n.lang
    // `shown` can change inside this very update: its words are on the page only once it is applied.
    void tick().then(() => {
      const keep = keepFitFor === text
      keepFitFor = null
      if (!keep) fit()
    })
  })

  $effect(() => {
    // The fonts arrive after the first layout and change the words' widths.
    if (typeof document.fonts?.ready?.then === 'function') void document.fonts.ready.then(fit)
  })
</script>

<h2 bind:this={heading}>
  {#each words as word, i (`${i}:${word}`)}
    {i > 0 ? ' ' : ''}
    <span
      class="w"
      class:not={word.startsWith('(')}
      style:opacity={word.startsWith('(') ? +notOpacity.toFixed(3) : null}
    >
      <span>{word}</span>
    </span>
  {/each}
</h2>

<style>
  h2 {
    font-weight: var(--fw-heavy);
    text-transform: uppercase;
    letter-spacing: var(--tracking-headline);
    /* One line in every language: fit() sets --fit when the line is wider than the column. */
    font-size: calc(var(--fs-headline) * var(--fit, 1));
    white-space: nowrap;
    line-height: var(--lh-headline);
    font-stretch: var(--stretch-wide);
    filter: var(--headline-filter);
  }
  .w {
    display: inline-block;
    overflow: hidden;
    vertical-align: top;
    padding: 0.22em 0.04em 0.06em 0;
    margin: -0.22em 0 -0.06em;
  }
  .w > span {
    display: inline-block;
  }
  .w.not {
    transition: opacity var(--dur-not-word) ease;
  }
  .w.not > span {
    color: transparent;
    -webkit-text-stroke: var(--headline-not-stroke) var(--fg);
  }
</style>
