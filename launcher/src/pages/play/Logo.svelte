<script lang="ts">
  import logo from '../../assets/logo/mandy-logo-full.svg'
</script>

<!--
  The Glow behind the big logo (INVENTORY 1.7): three colour layers cut to the logo's silhouette and blurred. A quick
  swell (soft), a tighter edge (tight) and a wave that grows out and fades (wave). The logo itself is the top bar's mark.
-->
<div class="mfx" aria-hidden="true" style:--logo-url="url({logo})">
  <span class="gw g-wave loop"><i></i></span>
  <span class="gw g-soft loop"><i></i></span>
  <span class="gw g-tight loop"><i></i></span>
</div>

<style>
  .mfx {
    position: absolute;
    left: var(--logo-play-x);
    top: var(--logo-play-y);
    width: var(--logo-play-w);
    height: var(--logo-play-h);
    z-index: 0;
    pointer-events: none;
    view-transition-name: lfx;
  }
  .gw {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .gw > i {
    position: absolute;
    inset: 0;
    display: block;
    -webkit-mask: var(--logo-url) center / contain no-repeat;
    mask: var(--logo-url) center / contain no-repeat;
  }
  .g-wave {
    filter: var(--glow-wave-blur);
    will-change: opacity, transform;
  }
  .g-wave > i {
    background: var(--glow-wave-grad);
  }
  .g-soft {
    filter: var(--glow-soft-blur);
    will-change: opacity, transform;
  }
  .g-soft > i {
    background: var(--glow-soft-grad);
    transform: scale(var(--glow-soft-scale));
  }
  .g-tight {
    filter: var(--glow-tight-blur);
    will-change: opacity;
  }
  .g-tight > i {
    background: var(--glow-tight-grad);
    transform: scale(var(--glow-tight-scale));
  }

  /* Zero specificity (:where): the motion rules of base.css on .loop (paused, reduced motion) always win. */
  :where(.g-soft.loop) {
    animation: loop-swell var(--dur-glow-swell) var(--ease-glow-swell) infinite alternate;
  }
  :where(.g-tight.loop) {
    animation: loop-edge var(--dur-glow-swell) var(--ease-glow-swell) infinite alternate;
  }
  :where(.g-wave.loop) {
    animation:
      loop-wave-grow var(--dur-glow-wave) var(--ease-wave-grow) infinite,
      loop-wave-fade var(--dur-glow-wave) var(--ease-glow-swell) infinite;
  }

  /* The glow comes in late after a page change (the logo travels first) and leaves at once (INVENTORY 1.7). */
  :global(::view-transition-group(lfx)) {
    animation: none;
  }
  :global(::view-transition-old(lfx)) {
    animation: vt-glow-out 160ms ease both;
  }
  :global(::view-transition-new(lfx)) {
    animation: vt-glow-in 520ms ease 620ms both;
  }
  @keyframes -global-vt-glow-out {
    to {
      opacity: 0;
    }
  }
  @keyframes -global-vt-glow-in {
    from {
      opacity: 0;
    }
  }
</style>
