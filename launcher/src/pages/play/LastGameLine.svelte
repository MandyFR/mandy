<script lang="ts">
  import { formatSpan } from '../../lib/i18n/format'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { playtimeLabel } from '../../lib/state/playtime'

  /** What the last game was like: its pictures a second, how long it was, and the time played in all. Nothing before a first one. */
  const { stats, playtime } = useStores()

  const parts = $derived.by((): string[] => {
    const last = stats.current
    if (!last?.lastPictures) return []
    const [, shown] = last.lastPictures
    const secs = (last.lastStopAt ?? 0) - (last.lastStartAt ?? 0)
    const all = playtimeLabel(playtime.current ?? null)
    return [
      t('play.last_game', { fps: String(shown) }),
      ...(secs >= 60 ? [formatSpan(Math.floor(secs / 60) * 60)] : []),
      ...(all ? [t('play.last_game.all', { time: all })] : []),
    ]
  })
</script>

{#if parts.length > 0}<p class="tnum" data-testid="last-game">{parts.join(' · ')}</p>{/if}

<style>
  p {
    margin: 0;
    font-size: var(--fs-control);
    line-height: 18px;
    color: var(--mute);
  }
</style>
