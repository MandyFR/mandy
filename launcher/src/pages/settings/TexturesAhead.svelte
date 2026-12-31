<script lang="ts">
  import { onDestroy } from 'svelte'
  import { formatLeft } from '../../lib/i18n/format'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { formatGb } from '../../lib/state/setupView'
  import { TEXTURES_ROOM, TEXTURES_SPARE, type TexturesChoice } from '../../lib/state/textures.svelte'
  import Button from '../../lib/ui/Button.svelte'
  import ProgressRing from '../../lib/ui/ProgressRing.svelte'
  import { messageOf } from '../../lib/util'

  /** Under the choice of the textures made ready ahead: the room it takes, how far it is, and its buttons. */
  const { textures, settings, engine, notices, processActive } = useStores()

  /** How long the first click keeps "delete" armed. */
  const ARM_MS = 5000
  /** Less than this is not worth a button: "0 GB". */
  const SMALL = 100 * 1024 ** 2

  const now = $derived(textures.now)
  const choice = $derived(settings.config.launch.texturesAhead as TexturesChoice)
  const wanted = $derived(choice === 'no' ? null : choice)
  const running = $derived(now?.running === true)
  const ready = $derived(wanted !== null && (now?.ready === 'all' || now?.ready === wanted))
  /** The game is told to use none of them. */
  const unused = $derived(settings.config.launch.dstorageCacheGb === 0)
  const lacks = $derived(wanted !== null && textures.lacking(wanted) > 0)
  const share = $derived(now && now.of > 0 ? now.done / now.of : null)

  const text = $derived.by((): string => {
    if (!now) return ''
    if (running) {
      return share === null
        ? t('settings.textures.begins')
        : t('settings.textures.running', { pct: Math.floor(share * 100), left: formatLeft(now.left) })
    }
    if (wanted === null) return ''
    if (unused) return t('settings.textures.unused')
    if (ready) return t('settings.textures.ready')
    const drive = { drive: now.drive, free: now.free === null ? '?' : formatGb(now.free) }
    if (lacks) {
      const needed = Math.max(0, TEXTURES_ROOM[wanted] - now.made) + TEXTURES_SPARE
      return t('settings.textures.no_room', { ...drive, needed: formatGb(needed) })
    }
    if (now.why === 'game') return t('settings.textures.by_game')
    if (now.why !== null && now.why !== 'room') return t('settings.textures.stopped', { why: now.why })
    return t('settings.textures.takes', { ...drive, needed: formatGb(TEXTURES_ROOM[wanted]) })
  })

  let armed = $state(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  onDestroy(() => clearTimeout(timer))

  async function act(what: () => Promise<void>): Promise<void> {
    try {
      await what()
    } catch (error) {
      notices.push({ tone: 'error', title: t('settings.textures.failed'), body: messageOf(error) })
    }
  }

  async function remove(): Promise<void> {
    clearTimeout(timer)
    if (!armed) {
      armed = true
      timer = setTimeout(() => (armed = false), ARM_MS)
      return
    }
    armed = false
    await act(() => textures.remove())
    void engine.refresh()
  }
</script>

{#if now && (text || now.made >= SMALL)}
  <div class="ahead" data-testid="textures-ahead">
    {#if running}<ProgressRing value={share} size={16} label={t('settings.paths.texturesAhead.label')} />{/if}
    <!-- (Said aloud when it changes, but not each step of the way.) -->
    <p id="textures-text" role={running ? undefined : 'status'}>{text}</p>
    {#if running}
      <Button variant="ghost" small disabled={textures.asked} onclick={() => void act(() => textures.pause())}>
        {t('settings.textures.pause')}
      </Button>
    {:else}
      {#if wanted !== null && !ready}
        <Button
          variant="primary"
          small
          disabled={textures.asked || lacks || unused || processActive()}
          describedby="textures-text"
          onclick={() => void act(() => textures.start(wanted))}
        >
          {now.done > 0 ? t('settings.textures.go_on') : t('settings.textures.start')}
        </Button>
      {/if}
      {#if now.made >= SMALL}
        <Button
          variant={armed ? 'danger' : 'ghost'}
          small
          disabled={textures.asked || processActive()}
          onclick={() => void remove()}
        >
          {armed
            ? t('settings.textures.delete_sure', { size: formatGb(now.made) })
            : t('settings.textures.delete', { size: formatGb(now.made) })}
        </Button>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .ahead {
    grid-column: 1 / -1;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
  }
  p {
    flex: 1 1 220px;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
    font-variant-numeric: tabular-nums;
  }
</style>
