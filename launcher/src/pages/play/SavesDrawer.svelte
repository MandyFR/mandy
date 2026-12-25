<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import Drawer from '../../lib/ui/Drawer.svelte'
  import SavesPanel from '../setup/SavesPanel.svelte'
  import { portal } from './portal'

  let { open, onclose }: { open: boolean; onclose: () => void } = $props()

  /** How many times it was opened: each one looks for the saves anew. */
  let opened = $state(0)
  let was = false
  $effect.pre(() => {
    if (open && !was) opened += 1
    was = open
  })
</script>

<div class="portal" use:portal data-testid="saves-drawer">
  <Drawer {open} title={t('play.saves.title')} {onclose}>
    {#if opened > 0}
      {#key opened}
        <SavesPanel tall />
      {/key}
    {/if}
  </Drawer>
</div>

<style>
  .portal {
    display: contents;
  }
</style>
