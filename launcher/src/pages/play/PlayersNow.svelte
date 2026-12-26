<script lang="ts">
  import { tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'

  const { players, motion } = useStores()

  // Asked for only while somebody can read it: this page open, the window in view.
  $effect(() => {
    if (motion.seen) return players.watch()
  })
</script>

{#if players.playing}
  <p data-testid="players-now">{tn('play.players_now', players.playing)}</p>
{/if}

<style>
  /* Under the headline, which stays where it is when the number comes. */
  p {
    position: absolute;
    left: 3px;
    top: 100%;
    margin-top: 2px;
    font-size: var(--fs-hint);
    color: var(--mute);
    white-space: nowrap;
  }
</style>
