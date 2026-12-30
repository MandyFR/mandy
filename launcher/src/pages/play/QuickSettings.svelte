<script lang="ts">
  import { t, tBackend } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import {
    cardName,
    dittoMissing,
    isRtx20or30,
    mfgUnlockerShown,
    pastTwoTimes,
    streamlineWanting,
    xefgTwoTimesOnly,
    xefgWrites,
  } from '../../lib/settings/rules'
  import { PS5_PRO, ps5ProTooHeavy } from '../../lib/settings/profile'
  import { sizeChoices } from '../../lib/state/sizeChoices'
  import { ps5ProUpscaler } from '../../lib/state/upscalingLabel'
  import { onMac } from '../../lib/util'
  import Button from '../../lib/ui/Button.svelte'
  import Drawer from '../../lib/ui/Drawer.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Select from '../../lib/ui/Select.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import { portal } from './portal'
  import { QUICK_ROWS, isTextLaunchKey, quickChoices, quickDimmed, quickLabel, quickValue } from './quick'

  let {
    open,
    onclose,
    onsettings,
  }: {
    open: boolean
    onclose: () => void
    /** "All settings": the settings page. */
    onsettings: () => void
  } = $props()

  const { settings, hardware, fgTools, runtimes, ditto, displays } = useStores()

  const config = $derived(settings.config)
  const values = $derived(settings.values)
  const sizes = $derived(
    sizeChoices(
      settings.definitions.find((d) => d.key === 'resolution')?.choices ?? [],
      config.launch,
      displays.current,
      hardware.current,
    ),
  )

  /** (The sizes of a MacBook's own screen are offered on that screen alone.) */
  $effect(() => {
    if (open && onMac()) void displays.refresh()
  })

  const twoTimesOnly = $derived(xefgTwoTimesOnly(values, hardware.current))

  const rows = $derived(
    QUICK_ROWS.map((row) => {
      const value = quickValue(row, config, values)
      return {
        row,
        value,
        dim: quickDimmed(row, config, values),
        options: quickChoices(
          row,
          value,
          sizes.map((size) => size.value),
          settings.definitions,
        ).map((v) => ({
          value: v,
          label: quickLabel(row, v),
          ...(row.id === 'resolution' ? sizes.find((size) => size.value === v) : undefined),
          // XeFG off an Intel card makes 2× only: 3× and up are shown, not offered.
          ...(row.id === 'frame_generation' && twoTimesOnly && pastTwoTimes(v)
            ? { disabled: true, title: t('settings.upscaling.xefg.two_times') }
            : {}),
        })),
      }
    }),
  )

  function set(id: string, value: string): void {
    const row = QUICK_ROWS.find((r) => r.id === id)
    if (!row) return
    const { source } = row
    if (id === 'console') settings.setGraphicsPreset(value, hardware.current)
    else if (source.kind === 'launch' && isTextLaunchKey(source.key, config.launch))
      settings.setLaunch(source.key, value)
    else if (source.kind === 'setting') {
      const more = xefgWrites(source.key, value, values, hardware.current)
      settings.setValue(source.key, value)
      for (const write of more) settings.setValue(write.key, write.value)
    }
  }

  /** The MFG Unlocker is only for an RTX 20 or 30 card, the only ones without DLSS frame generation of their own. */
  const series = $derived(
    isRtx20or30(hardware.current) ? (/rtx\s*(20|30)\d0/i.exec(cardName(hardware.current))?.[1] ?? null) : null,
  )

  /** DLSS frame generation on, on a card that has it through Streamline, and Streamline is not installed. */
  const noStreamline = $derived(streamlineWanting(values, hardware.current, runtimes.packages))

  const tools = $derived(fgTools.tools)
  const found = $derived.by(() => {
    if (!tools || (!tools.mfg_unlocker && !tools.optiscaler)) return null
    const names = [
      tools.optiscaler ? `OptiScaler${tools.optiscaler.version ? ` ${tools.optiscaler.version}` : ''}` : '',
      tools.mfg_unlocker ? `MFG Unlocker${tools.mfg_unlocker.version ? ` ${tools.mfg_unlocker.version}` : ''}` : '',
    ].filter(Boolean)
    const warn = tools.lines.find((line) => line.level === 'warn')
    return { names: names.join(', '), text: tBackend(warn ? warn.text : tools.summary), warn: warn !== undefined }
  })
</script>

<div class="portal" use:portal>
  <Drawer {open} title={t('drawer.title')} {onclose}>
    <p class="s">{t('drawer.applies')}</p>
    <div class="quick">
      {#each rows as { row, value, dim, options } (row.id)}
        {@const noDitto = dittoMissing(row.id, value, ditto.current)}
        <div class="row" class:dim>
          <div class="l">
            <b>{t(row.label)}</b>
            {#if dim && row.off}<span>{t(row.off)}</span>{:else if noDitto}<span>{t(noDitto)}</span>{/if}
            {#if row.id === 'console' && value === PS5_PRO}
              <span>
                {t('settings.graphics.console.ps5_pro.hint', { upscaler: ps5ProUpscaler(hardware.current) })}
              </span>
              {#if ps5ProTooHeavy(hardware.current)}
                <span>{t('settings.graphics.console.ps5_pro.memory')}</span>
              {/if}
            {/if}
          </div>
          <div class="ctl" inert={dim}>
            {#if row.control === 'select'}
              <Select label={t(row.label)} {options} {value} onchange={(v) => set(row.id, v)} />
            {:else}
              <Segmented label={t(row.label)} {options} {value} onchange={(v) => set(row.id, v)} />
            {/if}
          </div>
        </div>
      {/each}
    </div>
    {#if series}
      <div class="card" data-testid="mfg-card">
        <div>
          <b>{t('drawer.mfg.title', { series })}</b>
          {t('drawer.mfg.body')}
        </div>
        <Switch
          label={t('drawer.mfg.title', { series })}
          checked={mfgUnlockerShown(config.launch, settings.values)}
          onchange={(on) => settings.setMfgUnlocker(on, hardware.current)}
        />
      </div>
    {/if}
    {#if noStreamline}
      <div class="card fg warn" data-testid="streamline-missing">
        <div>{t('settings.upscaling.streamline.missing')}</div>
      </div>
    {/if}
    {#if found}
      <div class="card fg" class:warn={found.warn} data-testid="fg-tools">
        <div>
          <b>{t('drawer.fg_tools', { names: found.names })}</b>
          {found.text}
        </div>
      </div>
    {/if}
    <div class="all">
      <Button variant="ghost" small onclick={onsettings}>{t('drawer.all_settings')}</Button>
    </div>
  </Drawer>
</div>

<style>
  .portal {
    display: contents;
  }
  .s {
    color: var(--sub);
    font-size: var(--fs-control);
    margin-bottom: 8px;
  }
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 12px;
    min-height: var(--row-min-h-drawer);
    border-top: 1px solid var(--line);
    padding: 8px 0;
  }
  .quick > .row:first-child {
    border-top: 0;
  }
  .l {
    min-width: 0;
  }
  .l b {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .l span {
    display: block;
    font-size: var(--fs-hint);
    color: var(--fg);
    margin-top: 1px;
  }
  .dim .l,
  .dim .ctl {
    opacity: 0.42;
    pointer-events: none;
  }
  .card {
    margin-top: 12px;
    padding: 12px 14px;
    border-radius: var(--r-callout);
    background: var(--surface-card);
    box-shadow: inset 0 0 0 1px var(--line);
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 12px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .card b {
    color: var(--fg);
    font-weight: var(--fw-label);
    display: block;
  }
  .fg.warn b {
    color: var(--warn);
  }
  .all {
    /* At the foot while there is room, else right under the last card. */
    margin-top: auto;
    padding-top: 12px;
    align-self: flex-start;
  }
</style>
