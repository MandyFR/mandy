<script lang="ts">
  import { onDestroy } from 'svelte'
  import { t, tBackend } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { playtimeLabel } from '../../lib/state/playtime'
  import Button from '../../lib/ui/Button.svelte'
  import { messageOf } from '../../lib/util'

  /** SETTINGS › Launcher: the time played, and its reset (a second click confirms it, as for the shader cache). */
  const ARM_MS = 5000

  const { commands, notices, playtime, processActive } = useStores()

  const played = $derived(playtimeLabel(playtime.current))
  let armed = $state(false)
  let busy = $state(false)
  let timer: ReturnType<typeof setTimeout> | undefined

  onDestroy(() => clearTimeout(timer))

  async function click(): Promise<void> {
    clearTimeout(timer)
    if (!armed) {
      armed = true
      timer = setTimeout(() => (armed = false), ARM_MS)
      return
    }
    armed = false
    if (processActive()) return
    busy = true
    try {
      await commands.resetPlaytime()
      await playtime.refresh()
    } catch (error) {
      const title = t('settings.launcher.playtime.failed')
      notices.push({ tone: 'error', title, body: tBackend(messageOf(error)) })
    } finally {
      busy = false
    }
  }
</script>

<span class="played" data-testid="playtime">{played || t('settings.launcher.playtime.none')}</span>
{#if played}
  <Button variant={armed ? 'danger' : 'ghost'} small disabled={busy || processActive()} onclick={() => void click()}>
    {t(armed ? 'settings.launcher.playtime.confirm' : 'settings.launcher.playtime.reset')}
  </Button>
{/if}

<style>
  .played {
    margin-right: 10px;
    font-weight: var(--fw-semi);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
</style>
