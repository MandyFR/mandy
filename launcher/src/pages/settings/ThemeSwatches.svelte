<script lang="ts">
  import type { MessageId } from '../../lib/i18n/index.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { THEME_IDS, type ThemeId } from '../../lib/state/theme'
  import { useTouch } from './saveContext'

  /** The name of the group: the row's label. */
  let { label }: { label: string } = $props()

  const { settings } = useStores()
  const touch = useTouch()

  // Written out in full so that `pnpm i18n` sees every id.
  const NAME: Record<ThemeId, MessageId> = {
    sunset: 'settings.theme.sunset',
    ember: 'settings.theme.ember',
    ocean: 'settings.theme.ocean',
    mono: 'settings.theme.mono',
  }

  function choose(id: ThemeId): void {
    settings.setTheme(id)
    touch()
  }
</script>

<div class="themes" role="group" aria-label={label}>
  {#each THEME_IDS as id (id)}
    <button type="button" aria-pressed={settings.theme === id} onclick={() => choose(id)}>
      <i style:background="var(--swatch-{id})"></i>
      {t(NAME[id])}
    </button>
  {/each}
</div>

<style>
  .themes {
    display: flex;
    gap: 8px;
  }
  button {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-small);
    color: var(--mute);
  }
  i {
    width: 46px;
    height: 28px;
    border-radius: var(--r-control);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: box-shadow var(--dur-button) ease;
  }
  button[aria-pressed='true'] {
    color: var(--fg);
  }
  button[aria-pressed='true'] i {
    box-shadow: var(--swatch-ring);
  }
</style>
