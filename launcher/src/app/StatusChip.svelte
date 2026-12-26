<script lang="ts">
  import { statusChip } from '../lib/state/chip'
  import { mmss, shownRun } from '../lib/state/playView'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'

  let {
    dot = false,
  }: {
    /** The dot alone: PLAY says the state beside it in its headline, and the bar has little room. */
    dot?: boolean
  } = $props()

  const stores = useStores()
  const chip = $derived(
    statusChip(stores.screen, shownRun(stores.run.state, stores.prepare.state), stores.session.secs),
  )
  /**
   * While playing with the window not seen the chip says "Playing" without its time. Its words with the time, hidden,
   * keep the chip as wide as when the time shows: a narrower chip would move what follows it in the bar. Read once when the time goes (`peek` makes no timer), not again until it comes back.
   */
  const holder = $derived(
    stores.screen === 'playing' && stores.session.secs === null
      ? t('chip.playing', { time: mmss(stores.session.peek() ?? 0) })
      : null,
  )
  /** What a screen reader hears when the run changes state: the chip's words, without its clock or percentage. */
  const spoken = $derived(
    stores.screen === 'playing'
      ? t('play.headline.playing')
      : stores.screen === 'compiling-shaders'
        ? t('chip.compiling_unknown')
        : stores.screen === 'compiling-pipelines'
          ? t('chip.compiling_pipelines_unknown')
          : chip.text,
  )

  let words = $state<HTMLSpanElement>()
  let text = $state<HTMLSpanElement>()
  let brief = $state<HTMLSpanElement>()
  /** The words' number alone, its time or its percentage: what is said when the bar has no room for all of them. */
  const number = $derived(/\d+(?::\d+)+|\d+\s?%/.exec(chip.text)?.[0] ?? '')
  /** What the bar has room for. A letter or two of the words say nothing: then the number, or the dot alone. */
  let shows = $state<'words' | 'number' | 'dot'>('words')
  function measure(): void {
    if (!words || !text || !brief) return
    const room = words.clientWidth
    shows = text.scrollWidth <= room ? 'words' : number !== '' && brief.scrollWidth <= room ? 'number' : 'dot'
  }
  $effect(() => {
    void chip.text
    measure()
  })
  $effect(() => {
    if (!words || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(words)
    return () => observer.disconnect()
  })
</script>

<!--
  The children let presses through, so a drag that starts on the text moves the window. A screen reader gets the chip's
  words once, from the live region (no ticking clock or percentage): the visible text is hidden from it.
-->
<span
  class="chip"
  class:only={dot}
  data-shows={shows}
  title={chip.text}
  data-testid="status-chip"
  data-tone={chip.tone}
  data-tauri-drag-region
>
  <span class="dot" class:loop={chip.tone === 'busy'}></span>
  <span class="words" aria-hidden="true" bind:this={words}>
    <span data-testid="chip-text" bind:this={text}>{chip.text}</span>
    <span class="brief" bind:this={brief}>{number}</span>
    {#if holder}<span class="holder" data-testid="chip-holder">{holder}</span>{/if}
  </span>
  <span class="sr" role="status">{spoken}</span>
</span>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .chip,
  .words {
    min-width: 0;
  }
  .chip > * {
    pointer-events: none;
  }
  /*
   * The words and their hidden width holder share one grid cell: the cell is as wide as the wider of the two, and a
   * state too long for its place is not shown cut (its title has it): it keeps its place, unseen, for its number, or for
   * the dot, which goes to the end of it, beside the version.
   */
  .words {
    display: grid;
  }
  .words > * {
    grid-area: 1 / 1;
    overflow: hidden;
  }
  .brief {
    justify-self: start;
  }
  .holder,
  .chip:not([data-shows='number']) .brief,
  .chip:not([data-shows='words']) [data-testid='chip-text'] {
    visibility: hidden;
  }
  .chip[data-shows='dot'] {
    flex-direction: row-reverse;
  }
  .only .words {
    display: none;
  }
  /* Heard, not seen: the live region that announces a change of state. */
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: var(--r-round);
    background: var(--ok);
    transition: background-color var(--dur-chip-dot) ease;
  }
  .chip[data-tone='busy'] .dot {
    background: var(--accent);
  }
  .chip[data-tone='warn'] .dot {
    background: var(--warn);
  }
  .chip[data-tone='idle'] .dot {
    background: var(--sub);
  }
  /* Zero specificity (:where): the motion rules of base.css on .loop (paused, reduced motion) always win. */
  :where(.dot.loop) {
    animation: loop-blink var(--dur-blink-chip) ease-in-out infinite;
  }
</style>
