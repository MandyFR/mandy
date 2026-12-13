<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { createShortcuts } from '../../lib/state/shortcuts'
  import Button from '../../lib/ui/Button.svelte'

  /** SETTINGS › Game & Paths: makes the Desktop and Start menu shortcuts again, to the exe where it is now. */
  const { commands, notices } = useStores()

  let busy = $state(false)

  async function click(): Promise<void> {
    if (busy) return
    busy = true
    try {
      await createShortcuts(commands, (notice) => void notices.push(notice))
    } finally {
      busy = false
    }
  }
</script>

<Button variant="ghost" small disabled={busy} onclick={() => void click()}>
  {t('settings.shortcuts.button')}
</Button>
