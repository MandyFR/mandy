<script lang="ts">
  import type { Config } from '../../lib/backend/types'
  import { i18n, pickLanguage, t } from '../../lib/i18n/index.svelte'
  import { LAUNCH_FIELDS } from '../../lib/settings/fields'
  import type { LayoutOption, LayoutRow } from '../../lib/settings/layout'
  import { holdOf, offeredUnder } from '../../lib/settings/holds'
  import { PS5_PRO, hasDlss, ps5ProTooHeavy } from '../../lib/settings/profile'
  import {
    advancedWrongParts,
    isNvidiaOrUnknown,
    mfgUnlockerShown,
    pastTwoTimes,
    settingValue,
    xefgTwoTimesOnly,
  } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import { zoomCap } from '../../lib/state/zoom'
  import { advisedLabel, recommendedMisses, recommendedSetup } from '../../lib/state/recommended'
  import { commitRow, type RowInput } from '../../lib/state/settingsActions'
  import {
    definitionOfRow,
    rowHint,
    rowF1Choice,
    rowLabel,
    rowState,
    settingChoices,
    settingSliderText,
    settingSliderValue,
    sliderText,
    type Choice,
    type RowContext,
  } from '../../lib/state/settingsView'
  import Button from '../../lib/ui/Button.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Select from '../../lib/ui/Select.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import ClearCacheButton from './ClearCacheButton.svelte'
  import PathRow from './PathRow.svelte'
  import ShortcutsButton from './ShortcutsButton.svelte'
  import { useTouch } from './saveContext'
  import ThemeSwatches from './ThemeSwatches.svelte'
  import { messageOf } from '../../lib/util'

  let { row, ctx }: { row: LayoutRow; ctx: RowContext } = $props()

  const stores = useStores()
  const touch = useTouch()

  const definitionOf = (r: LayoutRow) => definitionOfRow(r, ctx.definitions)

  const current = $derived(rowState(row, ctx))
  // A setting the locale files do not know yet (a newer game's) shows the backend's English, not its ids (the search
  // and the recommended-settings card read the same text: `rowLabel`, `rowHint`).
  const label = $derived(rowLabel(row, ctx.definitions))

  const isLinuxNvProfile = $derived(
    row.source.kind === 'action' && row.source.key === 'nvProfile' && stores.hardware.current?.platform === 'linux',
  )
  // The driver profile is NVIDIA's: a card whose name is not known yet is taken for NVIDIA (`isNvidiaOrUnknown`).
  const noProfile = $derived(
    isLinuxNvProfile ||
      (row.source.kind === 'action' && row.source.key === 'nvProfile' && !isNvidiaOrUnknown(stores.hardware.current)),
  )

  // Interface size: the window caps the zoom (`zoomFor`); a size it cannot give says what it is limited to.
  const uiSize = $derived(row.source.kind === 'app' && row.source.key === 'uiSize')
  let win = $state({ width: window.innerWidth, height: window.innerHeight })
  $effect(() => {
    if (!uiSize) return
    const onResize = (): void => {
      win = { width: window.innerWidth, height: window.innerHeight }
    }
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  })
  const capped = $derived(uiSize ? zoomCap(win.width, win.height, stores.uiScale.setting) : null)

  // XeFG (Intel XeSS frame generation) off an Intel card makes 2× only: the frame generation row says so while it is on,
  // and offers no 3× and up.
  const xefgTwoTimes = $derived(
    row.id === 'frame_generation' && xefgTwoTimesOnly(stores.settings.values, stores.hardware.current),
  )
  const xefgNote = $derived(
    xefgTwoTimes && !['default', 'off'].includes(settingValue(stores.settings.values, 'frame_generation')),
  )

  // A setting the game holds because the picture breaks above: the choices above are not shown.
  const hold = $derived(row.source.kind === 'setting' ? holdOf(row.source.key, ctx.config.launch.advanced) : null)

  // PS5 Pro chosen: what it is, and on a card under 12 GB that it may be too heavy (it is offered all the same).
  const ps5Pro = $derived(
    row.id === 'console' && current.value === PS5_PRO
      ? [
          t('settings.graphics.console.ps5_pro.hint', { upscaler: hasDlss(stores.hardware.current) ? 'DLSS' : 'FSR' }),
          ...(ps5ProTooHeavy(stores.hardware.current) ? [t('settings.graphics.console.ps5_pro.memory')] : []),
        ].join(' ')
      : null,
  )

  // A greyed row says why instead of what it does.
  const hint = $derived(
    current.dimmed && row.off
      ? t(row.off)
      : xefgNote
        ? t('settings.upscaling.xefg.two_times')
        : isLinuxNvProfile
          ? t('settings.paths.nvProfile.linux')
          : noProfile
            ? t('settings.paths.nvProfile.not_nvidia')
            : ps5Pro !== null
              ? ps5Pro
              : row.hint
                ? rowHint(row, ctx.definitions)
                : capped !== null
                  ? t('settings.paths.uiSize.capped', { pct: Math.round(capped * 100) })
                  : '',
  )
  const text = $derived(String(current.value))
  // The game's F1 menu choice of a launch option the launcher leaves at its default (display mode, budgets, MFG
  // Unlocker): PLAY passes nothing over it, so the row shows it (`rowF1Choice`).
  const f1 = $derived(rowF1Choice(row, ctx))

  /** The name of the language the system asks for, in the window's language ("Auto (English)"). */
  function systemLanguageName(): string {
    const code = pickLanguage('', navigator.languages)
    try {
      return new Intl.DisplayNames([i18n.lang], { type: 'language' }).of(code) ?? code
    } catch {
      return code
    }
  }

  const choices = $derived.by((): Choice[] => {
    if (row.source.kind === 'setting') {
      const list = settingChoices(row.source.key, ctx.definitions, text)
      if (hold) return list.filter((choice) => offeredUnder(hold, choice.value))
      if (!xefgTwoTimes) return list
      const why = t('settings.upscaling.xefg.two_times')
      return list.map((choice) => (pastTwoTimes(choice.value) ? { ...choice, disabled: true, title: why } : choice))
    }
    const named = (option: LayoutOption): string =>
      option.label
        ? option.label === 'settings.paths.language.option.auto'
          ? t(option.label, { language: systemLanguageName() })
          : t(option.label)
        : option.value
    return (row.options ?? []).map((option) => {
      // "Game default" says which mode the game's F1 menu keeps.
      const kept = f1 !== null && option.value === 'default' ? row.options?.find((o) => o.value === f1) : undefined
      return {
        value: option.value,
        label: kept ? t('settings.f1.default_kept', { default: named(option), value: named(kept) }) : named(option),
      }
    })
  })

  function commit(input: RowInput): void {
    commitRow(stores, row, input)
    touch(row.source.kind === 'app' && row.source.key === 'uiSize')
  }

  // Sliders: the number shown while the thumb moves, and the one written when it is let go.
  let live = $state<number | null>(null)
  const range = $derived(row.range ?? { min: 0, max: 1, step: 1 })
  const sliderNow = $derived.by(() => {
    if (live !== null) return live
    return row.source.kind === 'setting' ? settingSliderValue(row, text, definitionOf(row)) : Number(current.value)
  })
  const fill = $derived(((sliderNow - range.min) / (range.max - range.min)) * 100)

  function release(event: Event): void {
    const value = Number((event.currentTarget as HTMLInputElement).value)
    live = null
    if (row.source.kind === 'setting') {
      commit(settingSliderText(value, definitionOf(row)))
    } else {
      commit(value)
    }
  }

  // Number fields (launch options): empty is "not set", anything else must be a number the backend accepts.
  const field = $derived(
    row.source.kind === 'launch' ? LAUNCH_FIELDS.find((f) => f.key === (row.source as { key: string }).key) : undefined,
  )
  const unit = $derived.by(() => {
    if (field?.unit === 'MB') return t('settings.unit.mb')
    if (field?.unit === 'GB') return t('settings.unit.gb')
    return ''
  })
  const placeholder = $derived(
    f1 !== null ? t('settings.f1.number', { value: f1 }) : (field?.placeholder ?? t('settings.number.placeholder')),
  )

  function commitNumber(event: Event): void {
    const input = event.currentTarget as HTMLInputElement
    const raw = input.value.trim()
    if (raw === '') return commit(null)
    const number = Number(raw)
    const bad =
      !Number.isFinite(number) ||
      (field?.control === 'integer' && !Number.isSafeInteger(number)) ||
      (field?.min !== undefined && number < field.min)
    if (bad) {
      stores.notices.push({ tone: 'error', title: t('settings.error.number', { what: label }) })
      input.value = current.value === '' ? '' : String(current.value)
      return
    }
    commit(number)
  }

  const wrongParts = $derived(
    row.id === 'raw' && row.source.kind === 'launch' ? advancedWrongParts(String(current.value)) : [],
  )

  // The NVIDIA driver profile is a run of its own (a `profile` process), not a value.
  async function applyProfile(): Promise<void> {
    try {
      await stores.settings.flush()
      await stores.commands.startProcess($state.snapshot(stores.settings.config) as Config, 'profile', false)
    } catch (error) {
      stores.notices.push({
        tone: 'error',
        title: t('settings.nv_profile.failed'),
        body: messageOf(error),
      })
    }
  }

  const wide = $derived(row.control === 'text')

  // The launcher's advice for this PC (the block at the top of Graphics and Upscaling): a row it covers that differs
  // from it says what it advises, next to the value. Nothing on a row that is already as advised.
  const advised = $derived(
    recommendedMisses(recommendedSetup(stores.hardware.current), stores.settings.config, stores.settings.values)[
      row.id
    ] ?? null,
  )
</script>

<div
  class="row"
  class:mod={!current.isDefault}
  class:dim={current.dimmed}
  class:wide
  data-row={row.id}
  data-changed={current.isDefault ? undefined : 'true'}
  data-dimmed={current.dimmed ? 'true' : undefined}
>
  <div class="l">
    <b>{label}</b>
    {#if hint}<span id="hint-{row.id}">{hint}</span>{/if}
  </div>
  <div class="ctl" class:marked={advised !== null} inert={current.dimmed}>
    {#if advised !== null}
      <span class="advised" data-testid="advised-{row.id}">
        {t('settings.reco.mark', { value: advisedLabel(row.id, advised) })}
      </span>
    {/if}
    {#if row.control === 'segmented'}
      <Segmented {label} options={choices} value={text} onchange={(value) => commit(value)} />
    {:else if row.control === 'select'}
      <Select {label} options={choices} value={text} onchange={(value) => commit(value)} />
    {:else if row.control === 'switch'}
      <Switch
        {label}
        checked={row.source.kind === 'launch' && row.source.key === 'useMfgUnlocker'
          ? mfgUnlockerShown(ctx.config.launch, ctx.values)
          : Boolean(current.value)}
        onchange={(value) => commit(value)}
      />
    {:else if row.control === 'slider'}
      <span class="rng">
        <input
          type="range"
          aria-label={label}
          min={range.min}
          max={range.max}
          step={range.step}
          value={sliderNow}
          style:--v="{fill}%"
          oninput={(event) => (live = Number(event.currentTarget.value))}
          onchange={release}
        />
        <output>{sliderText(row, sliderNow)}</output>
      </span>
    {:else if row.control === 'number'}
      <span class="num">
        <input
          type="text"
          inputmode="decimal"
          aria-label={label}
          {placeholder}
          value={String(current.value)}
          onchange={commitNumber}
        />
        {#if unit}<span>{unit}</span>{/if}
      </span>
    {:else if row.control === 'text'}
      <input
        class="txt"
        type="text"
        aria-label={label}
        placeholder="LEONIDA_NAME=value; …"
        value={String(current.value)}
        spellcheck="false"
        onchange={(event) => commit(event.currentTarget.value)}
      />
    {:else if row.control === 'path'}
      <PathRow {row} />
    {:else if row.control === 'themes'}
      <ThemeSwatches {label} />
    {:else if row.control === 'button'}
      {#if row.source.kind === 'action' && row.source.key === 'clearCache'}
        <ClearCacheButton />
      {:else if row.source.kind === 'action' && row.source.key === 'shortcuts'}
        <ShortcutsButton />
      {:else}
        <Button
          variant="ghost"
          small
          disabled={noProfile}
          describedby={noProfile ? `hint-${row.id}` : undefined}
          onclick={() => void applyProfile()}
        >
          <span aria-hidden="true">{t('settings.apply')}</span>
          <span class="sr">{t('settings.apply')} {label}</span>
        </Button>
      {/if}
    {/if}
  </div>
  {#if wrongParts.length > 0}
    <p class="wrong">{t('settings.advanced.raw.wrong', { parts: wrongParts.join('; ') })}</p>
  {/if}
</div>

<style>
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 18px;
    min-height: var(--row-min-h);
    border-top: 1px solid var(--line);
    padding: 8px 0;
  }
  .row.wide {
    grid-template-columns: 1fr;
    gap: 8px;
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
    color: var(--mute);
    margin-top: 1px;
  }
  .row.mod .l b::after {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: var(--r-round);
    background: var(--pink);
  }
  .ctl.marked {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .advised {
    white-space: nowrap;
    font-size: var(--fs-hint);
    color: var(--sub);
  }
  .row.dim .l,
  .row.dim .ctl {
    opacity: var(--dim-opacity);
    pointer-events: none;
  }
  .row.dim .l span {
    color: var(--fg);
  }
  /* Read by screen readers only: the button's name says which profile it applies. */
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .wrong {
    grid-column: 1 / -1;
    font-size: var(--fs-hint);
    color: var(--warn);
  }

  .rng {
    display: inline-flex;
    align-items: center;
    gap: 12px;
  }
  .rng input {
    -webkit-appearance: none;
    appearance: none;
    width: var(--range-w);
    height: var(--range-h);
    border-radius: var(--r-bar);
    background:
      linear-gradient(var(--cream), var(--cream)) 0 0 / var(--v, 50%) 100% no-repeat,
      var(--ui-switch-off);
    cursor: pointer;
  }
  .rng input::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: var(--range-thumb);
    height: var(--range-thumb);
    border-radius: var(--r-round);
    background: var(--white);
    box-shadow: 0 0 0 4px var(--range-thumb-ring);
  }
  .rng output {
    min-width: 44px;
    text-align: right;
    font-variant-numeric: tabular-nums;
    color: var(--fg);
    font-weight: var(--fw-semi);
    font-size: var(--fs-control);
    white-space: nowrap;
  }
  .num {
    display: inline-flex;
    align-items: center;
    height: var(--number-h);
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    overflow: hidden;
  }
  .num input {
    width: var(--number-input-w);
    padding: 0 10px;
    height: 100%;
    font-size: var(--fs-control);
    font-weight: var(--fw-semi);
    font-variant-numeric: tabular-nums;
  }
  .num input::placeholder {
    color: var(--sub);
    font-weight: var(--fw-medium);
  }
  .num span {
    padding: 0 10px;
    font-size: var(--fs-small);
    color: var(--sub);
    border-left: 1px solid var(--line);
    height: 100%;
    display: grid;
    place-items: center;
  }
  .txt {
    width: 100%;
    height: var(--text-field-h);
    padding: 0 12px;
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    font: var(--fw-medium) var(--fs-text-field) / var(--lh-text-field) var(--font-mono);
  }
  .txt::placeholder {
    color: var(--sub);
  }
</style>
