<script lang="ts">
  import { onDestroy } from 'svelte'
  import type { Config } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import { messageOf } from '../../lib/util'

  /** How long the first click keeps the button armed. */
  const ARM_MS = 5000

  /** Only what the native engine made: its size is on the button. */
  let { native = false }: { native?: boolean } = $props()

  const { commands, settings, prepare, notices, engine, textures } = useStores()

  type Phase = 'idle' | 'armed' | 'busy' | 'done'
  let phase = $state<Phase>('idle')
  let timer: ReturnType<typeof setTimeout> | undefined

  onDestroy(() => clearTimeout(timer))

  async function click(): Promise<void> {
    if (phase === 'idle') {
      phase = 'armed'
      timer = setTimeout(() => {
        if (phase === 'armed') phase = 'idle'
      }, ARM_MS)
      return
    }
    if (phase !== 'armed') return
    clearTimeout(timer)
    phase = 'busy'
    try {
      await settings.flush()
      await commands.clearShaderCache($state.snapshot(settings.config) as Config, native)
      await Promise.all([prepare.refresh(), engine.refresh(), textures.refresh()])
      phase = 'done'
    } catch (error) {
      phase = 'idle'
      notices.push({
        tone: 'error',
        title: t('settings.clear_cache.failed'),
        body: messageOf(error),
      })
    }
  }
</script>

<Button
  variant={phase === 'armed' ? 'danger' : 'ghost'}
  small
  disabled={phase === 'busy' || phase === 'done'}
  onclick={click}
>
  {#if phase === 'armed'}
    {t('settings.clear_cache.confirm')}
  {:else if phase === 'done'}
    {t('settings.clear_cache.done')}
  {:else}
    {native ? t('settings.clear_cache.size', { size: formatBytes(engine.made) }) : t('settings.clear_cache.button')}
  {/if}
</Button>
