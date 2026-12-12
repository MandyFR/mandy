<script lang="ts">
  let { value, size = 24, label }: { value: number | null; size?: number; label?: string } = $props()

  const R = 9
  const CIRCUMFERENCE = 2 * Math.PI * R

  const fraction = $derived(value === null ? null : Math.min(1, Math.max(0, value)))
  const percent = $derived(fraction === null ? undefined : Math.round(fraction * 100))
</script>

<!-- viewBox 24: the ring scales with `size`. Without a label it is decoration next to a text. -->
<svg
  class="ring"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  role={label ? 'progressbar' : undefined}
  aria-label={label}
  aria-valuemin={label ? 0 : undefined}
  aria-valuemax={label ? 100 : undefined}
  aria-valuenow={label ? percent : undefined}
  aria-hidden={label ? undefined : 'true'}
>
  <circle class="track" cx="12" cy="12" r={R} />
  {#if fraction === null}
    <g class="spin loop">
      <circle class="arc" cx="12" cy="12" r={R} stroke-dasharray="{CIRCUMFERENCE * 0.28} {CIRCUMFERENCE}" />
    </g>
  {:else}
    <circle
      class="arc still"
      cx="12"
      cy="12"
      r={R}
      stroke-dasharray={CIRCUMFERENCE}
      stroke-dashoffset={CIRCUMFERENCE * (1 - fraction)}
    />
  {/if}
</svg>

<style>
  .ring {
    flex: none;
  }
  circle {
    fill: none;
    stroke-width: 2.5;
  }
  .track {
    stroke: var(--ui-switch-off);
  }
  .arc {
    stroke: var(--cream);
    stroke-linecap: round;
  }
  .still {
    transform: rotate(-90deg);
    transform-origin: 12px 12px;
    transition: stroke-dashoffset var(--dur-play-fill) var(--ease-out);
  }
  .spin {
    transform-box: view-box;
    transform-origin: 12px 12px;
  }
  /* Zero specificity (:where): the motion rules of base.css on .loop (paused, reduced motion) always win. */
  :where(.spin.loop) {
    animation: loop-spin 1s linear infinite;
  }
  @keyframes loop-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
