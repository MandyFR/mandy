<script lang="ts">
  import { formatCount } from '../../lib/i18n/format'
  import { t, tId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { onMac } from '../../lib/util'
  import Card from './Card.svelte'

  const { hardware, settings } = useStores()

  const NONE = '—'

  /** "series-x" and "Series X" both read "Series X"; the settings tables may carry a translation. */
  function presetName(id: string): string {
    if (id.trim() === '') return NONE
    const slug = id
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '_')
    const plain = id
      .trim()
      .split(/[-_\s]+/)
      .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
      .join(' ')
    return tId(`setting.console.choice.${slug}`, plain)
  }

  const gpu = $derived(hardware.current?.gpu || NONE)
  /** The name players know a card by, which fits the card: "RTX 4070 Laptop GPU". The whole one is in the title. */
  const short = $derived(gpu.replace(/^(?:NVIDIA )?GeForce |^AMD |^Intel\(R\) /, ''))
  const vram = $derived.by(() => {
    const bytes = hardware.current?.vramBytes
    return bytes ? t('setup.pc.gb', { n: formatCount(Math.round(bytes / 1024 ** 3)) }) : NONE
  })
  const driver = $derived(hardware.current?.driver || NONE)
  const preset = $derived(presetName(settings.config.launch.console))
  /** A Mac's chip has no memory and no driver of its own: such a line is left out there, not shown empty. */
  const said = (value: string): boolean => value !== NONE || !onMac()
</script>

<Card title={t('setup.pc.title')}>
  <dl class="pc">
    <dt>{t('setup.pc.card')}</dt>
    <dd title={gpu}>{short}</dd>
    {#if said(vram)}
      <dt>{t('setup.pc.vram')}</dt>
      <dd>{vram}</dd>
    {/if}
    {#if said(driver)}
      <dt>{t('setup.pc.driver')}</dt>
      <dd>{driver}</dd>
    {/if}
    <dt>{t('setup.pc.preset')}</dt>
    <dd>{preset}</dd>
  </dl>
</Card>

<style>
  .pc {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 5px 14px;
    font-size: var(--fs-control);
  }
  dt {
    color: var(--sub);
  }
  /* One line each: a long card name is cut with an ellipsis, its full name in the title. */
  dt {
    white-space: nowrap;
  }
  dd {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    margin: 0;
    text-align: right;
    font-weight: var(--fw-semi);
    font-variant-numeric: tabular-nums;
  }
</style>
