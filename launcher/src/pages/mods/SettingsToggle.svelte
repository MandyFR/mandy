<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'

  /** Opens and closes a mod's own settings, under its row. */
  let { name, open, onclick }: { name: string; open: boolean; onclick: () => void } = $props()
</script>

<button
  type="button"
  aria-expanded={open}
  aria-label={t('mods.settings.of', { name })}
  title={t('mods.settings.button')}
  {onclick}
>
  <svg viewBox="0 0 20 20" aria-hidden="true">
    <path d="M3 6h7M14 6h3M3 14h3M10 14h7" />
    <circle cx="12" cy="6" r="2" />
    <circle cx="8" cy="14" r="2" />
  </svg>
</button>

<style>
  button {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-button);
  }
  button:hover,
  button[aria-expanded='true'] {
    background: var(--ui-hover);
  }
  svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: var(--mute);
    stroke-width: 1.5;
    stroke-linecap: round;
  }
  button:hover svg,
  button[aria-expanded='true'] svg {
    stroke: var(--fg);
  }
</style>
