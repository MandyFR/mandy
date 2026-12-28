<script lang="ts">
  import { useStores } from '../lib/state/context'

  /**
   * The light round the window while the native engine is chosen, on every page: nobody starts the experimental engine
   * without seeing it. (On a Mac there is no other.) Decoration only; the words are `NativeBadge`'s. It rests while the game runs.
   */
  const { engine, run } = useStores()
</script>

{#if engine.marked}
  <div class="aura" class:rests={run.state.kind === 'playing'} aria-hidden="true" data-testid="native-aura">
    <span class="light left loop"></span>
    <span class="light right loop"></span>
    <span class="rim loop"></span>
  </div>
{/if}

<style>
  .aura {
    position: absolute;
    inset: 0;
    z-index: 4;
    overflow: hidden;
    pointer-events: none;
    transition: opacity var(--dur-video-filter) ease;
    animation: native-in 700ms var(--ease-out) backwards;
  }
  :global(:root[data-motion='off']) .aura {
    animation: none;
  }
  @keyframes native-in {
    from {
      opacity: 0;
    }
  }
  .aura.rests {
    opacity: 0.35;
  }
  .light {
    position: absolute;
    width: 78%;
    height: 96%;
    will-change: opacity, transform;
  }
  .left {
    left: -34%;
    top: -34%;
    background: var(--native-light-left);
  }
  .right {
    right: -26%;
    bottom: -42%;
    background: var(--native-light-right);
  }
  .rim {
    position: absolute;
    inset: 0;
    box-shadow: var(--native-rim);
    will-change: opacity;
  }
  /* Zero specificity (:where): the motion rules of base.css on .loop always win. */
  :where(.light.loop) {
    animation: loop-native-drift 9s ease-in-out infinite alternate;
  }
  :where(.right.loop) {
    animation-delay: -4.5s;
  }
  :where(.rim.loop) {
    animation: loop-native-breathe 4.5s ease-in-out infinite alternate;
  }
  @keyframes loop-native-drift {
    0% {
      opacity: 0.7;
      transform: translate(0, 0) scale(1);
    }
    100% {
      opacity: 1;
      transform: translate(5%, 4%) scale(1.12);
    }
  }
  @keyframes loop-native-breathe {
    0% {
      opacity: 0.55;
    }
    100% {
      opacity: 1;
    }
  }
</style>
