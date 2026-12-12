<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import type { Definition } from '../../lib/backend/types'
  import { definitionRow, untestedGroups, type RowContext } from '../../lib/state/settingsView'
  import Fold from './Fold.svelte'
  import SettingRow from './SettingRow.svelte'

  let {
    definitions,
    ctx,
    animate = false,
  }: { definitions: Definition[]; ctx: RowContext; animate?: boolean } = $props()

  const groups = $derived(untestedGroups(definitions))
  const byKey = $derived(new Map(definitions.map((d) => [d.key, d])))
  let open = $state(false)
</script>

<Fold
  title={t('settings.untested.title')}
  subtitle={tn('settings.untested.hint', definitions.length)}
  bind:open
  {animate}
>
  {#each groups as group (group.id)}
    <div class="sec">
      <h3>{t(group.title)}</h3>
      {#each group.keys as key (key)}
        {@const definition = byKey.get(key)}
        {#if definition}
          <SettingRow row={definitionRow(definition)} {ctx} />
        {/if}
      {/each}
    </div>
  {/each}
</Fold>
