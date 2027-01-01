<script lang="ts">
  import { onDestroy, onMount } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { formatGb } from '../../lib/state/setupView'
  import Button from '../../lib/ui/Button.svelte'
  import { messageOf } from '../../lib/util'

  /** Under the choice of the textures the card unpacks itself: how large they are and where, and the files they need. */
  const { cardTextures, runtimes, settings, engine, dialogs, notices, processActive } = useStores()

  /** How long the first click keeps "empty" armed. */
  const ARM_MS = 5000
  /** Less than this is not worth a button: "0 GB". */
  const SMALL = 100 * 1024 ** 2

  onMount(() => {
    if (!runtimes.checked) void runtimes.refresh()
  })

  const now = $derived(cardTextures.now)
  const wanted = $derived(settings.config.launch.cardTextures !== 'no')
  const text = $derived.by((): string => {
    if (!now || !wanted) return ''
    if (cardTextures.lacksFiles) return t(runtimes.busy ? 'settings.cardTextures.fetching' : 'settings.cardTextures.lacks')
    return t('settings.cardTextures.holds', {
      size: formatGb(now.bytes),
      drive: now.drive,
      free: now.free === null ? '?' : formatGb(now.free),
    })
  })

  let armed = $state(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  onDestroy(() => clearTimeout(timer))

  async function act(what: () => Promise<void>): Promise<void> {
    try {
      await what()
    } catch (error) {
      notices.push({ tone: 'error', title: t('settings.cardTextures.failed'), body: messageOf(error) })
    }
  }

  async function choose(): Promise<void> {
    await act(async () => {
      const picked = await dialogs.pickFolder(
        settings.config.launch.cardTexturesDir || undefined,
        t('settings.path.pick_folder'),
      )
      if (picked) await cardTextures.move(picked)
    })
  }

  async function clear(): Promise<void> {
    clearTimeout(timer)
    if (!armed) {
      armed = true
      timer = setTimeout(() => (armed = false), ARM_MS)
      return
    }
    armed = false
    await act(() => cardTextures.clear())
    void engine.refresh()
  }
</script>

{#if now && (wanted || now.bytes >= SMALL)}
  <div class="kept" data-testid="card-textures">
    <p role="status" title={now.folder}>{text}</p>
    {#if wanted && cardTextures.lacksFiles}
      <Button
        variant="primary"
        small
        disabled={runtimes.busy || !settings.config.paths.leonidaExe}
        onclick={() => void cardTextures.fetch()}
      >
        {t('settings.upscaling.runtime.install', { name: 'Microsoft DirectStorage' })}
      </Button>
    {/if}
    {#if wanted}
      <Button variant="ghost" small disabled={cardTextures.asked || processActive()} onclick={() => void choose()}>
        {t('settings.cardTextures.folder')}
      </Button>
      {#if settings.config.launch.cardTexturesDir}
        <Button
          variant="ghost"
          small
          disabled={cardTextures.asked || processActive()}
          onclick={() => void act(() => cardTextures.move(''))}
        >
          {t('settings.cardTextures.usual')}
        </Button>
      {/if}
    {/if}
    {#if now.bytes >= SMALL}
      <Button
        variant={armed ? 'danger' : 'ghost'}
        small
        disabled={cardTextures.asked || processActive()}
        onclick={() => void clear()}
      >
        {armed
          ? t('settings.cardTextures.clear_sure', { size: formatGb(now.bytes) })
          : t('settings.cardTextures.clear', { size: formatGb(now.bytes) })}
      </Button>
    {/if}
  </div>
{/if}

<style>
  .kept {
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
