<script lang="ts">
  import { onMount } from 'svelte'
  import { EASE_OUT, WORD_RISE_DELAY_MS, WORD_RISE_MS, WORD_RISE_STEP_MS, canAnimate } from './play/motion'

  let {
    text,
    animate,
  }: {
    /** The page's title, already in the language. */
    text: string
    /** Motion may run: the words rise once, when the page arrives. Off, the title is simply there. */
    animate: boolean
  } = $props()

  let heading: HTMLHeadingElement | undefined = $state()
  const words = $derived(text.split(' '))

  // The mockup's page change (goPage): each word of the new page's title rises out of its mask, as PLAY's headline does.
  // Once per arrival: a language change later swaps the words without motion.
  onMount(() => {
    if (!animate || !heading) return
    heading.querySelectorAll('.w > span').forEach((word, i) => {
      if (!canAnimate(word)) return
      word.animate([{ transform: 'translateY(110%)' }, { transform: 'none' }], {
        duration: WORD_RISE_MS,
        delay: WORD_RISE_DELAY_MS + i * WORD_RISE_STEP_MS,
        easing: EASE_OUT,
        fill: 'backwards',
      })
    })
  })
</script>

<h2 bind:this={heading}>
  {#each words as word, i (i)}
    {i > 0 ? ' ' : ''}
    <span class="w"><span>{word}</span></span>
  {/each}
</h2>
<!-- The sweep under the logo, in the accent: the one touch of colour in a page's head. -->
<svg class="sweep" viewBox="0 0 58 9" aria-hidden="true"><path d="M2 7C16 3.6 34 2 52 2.4c4.6.1 5 2.6 2.6 4.4" /></svg>

<style>
  h2 {
    font-weight: var(--fw-bold);
    letter-spacing: var(--tracking-headline);
    font-size: var(--fs-page-headline);
    line-height: var(--lh-page-headline);
    font-stretch: var(--stretch-mid);
  }
  .sweep {
    display: block;
    width: 58px;
    height: 9px;
    margin-top: 4px;
    fill: none;
    stroke: var(--accent);
    stroke-width: 3;
    stroke-linecap: round;
  }
  /* Each word rises inside its own mask (the mockup's `h2 .w`): the padding keeps accents and descenders unclipped. */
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
</style>
