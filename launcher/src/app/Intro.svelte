<script lang="ts">
  import logo from '../assets/logo/mandy-logo-full.svg'
  import { INTRO_MS, UI_IN_MS } from './intro'

  let { onuiin, onend }: { onuiin: () => void; onend: () => void } = $props()

  // Two timers, armed once: the interface comes in during the reveal, then the intro is over.
  $effect(() => {
    const comeIn = setTimeout(() => onuiin(), UI_IN_MS)
    const done = setTimeout(() => onend(), INTRO_MS)
    return () => {
      clearTimeout(comeIn)
      clearTimeout(done)
    }
  })
</script>

<!-- A press anywhere on the window skips it: the shell listens for that, so the overlay has no handler of its own. -->
<div class="intro" data-testid="intro" aria-hidden="true">
  <div class="glow"></div>
  <img class="logo" src={logo} alt="" />
</div>

<style>
  .intro {
    position: absolute;
    inset: 0;
    z-index: 20;
    background: var(--intro-bg);
  }
  .glow {
    position: absolute;
    inset: 0;
    background: var(--intro-glow);
    opacity: 0;
    animation: intro-glow var(--dur-intro-glow) linear forwards;
  }
  .logo {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 360px;
    height: 360px;
    margin: -180px 0 0 -180px;
    object-fit: contain;
    opacity: 0;
    animation: intro-logo var(--dur-intro-logo) var(--ease-out) forwards;
  }
  @keyframes intro-glow {
    0% {
      opacity: 0;
    }
    30% {
      opacity: 1;
    }
    100% {
      opacity: 0.6;
    }
  }
  @keyframes intro-logo {
    0% {
      opacity: 0;
      transform: scale(0.9);
      filter: blur(6px);
    }
    35% {
      opacity: 1;
      transform: scale(1);
      filter: blur(0);
    }
    60% {
      opacity: 1;
    }
    100% {
      opacity: 0;
      transform: scale(1.06);
    }
  }
</style>
