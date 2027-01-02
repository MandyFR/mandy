<script lang="ts">
  import type { Config } from '../../lib/backend/types'
  import { i18n, pickLanguage, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { LAUNCH_FIELDS } from '../../lib/settings/fields'
  import { onByItself, type LayoutOption, type LayoutRow } from '../../lib/settings/layout'
  import { holdOf, offeredUnder } from '../../lib/settings/holds'
  import { PS5_PRO, ps5ProTooHeavy } from '../../lib/settings/profile'
  import { renderSize } from '../../lib/settings/renderSize'
  import {
    advancedWrongParts,
    dittoMissing,
    isNvidiaOrUnknown,
    mfgUnlockerShown,
    offeredWithDitto,
    pastTwoTimes,
    settingValue,
    xefgTwoTimesOnly,
  } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import { zoomCap } from '../../lib/state/zoom'
  import { advisedLabel, recommendedSetup, rowAdvice } from '../../lib/state/recommended'
  import { displayChoices } from '../../lib/state/displayChoices'
  import { minimizesByDefault } from '../../lib/state/playWindow.svelte'
  import { sizeChoices } from '../../lib/state/sizeChoices'
  import { commitRow, type RowInput } from '../../lib/state/settingsActions'
  import {
    definitionOfRow,
    knownDefault,
    nativeHold,
    nativeLack,
    rowHint,
    rowF1Choice,
    rowLabel,
    rowState,
    searchText,
    settingChoices,
    settingSliderText,
    settingSliderValue,
    shownChoice,
    sliderText,
    stepChoices,
    stepFromAuto,
    type Choice,
    type RowContext,
  } from '../../lib/state/settingsView'
  import { currentName, modeLabel, ps5ProUpscaler } from '../../lib/state/upscalingLabel'
  import Button from '../../lib/ui/Button.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Select from '../../lib/ui/Select.svelte'
  import Stepper from '../../lib/ui/Stepper.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import ClearCacheButton from './ClearCacheButton.svelte'
  import GivenZipButton from './GivenZipButton.svelte'
  import type { Help } from './help.svelte'
  import PathRow from './PathRow.svelte'
  import PlaytimeButton from './PlaytimeButton.svelte'
  import Row from './Row.svelte'
  import ShortcutsButton from './ShortcutsButton.svelte'
  import TexturesAhead from './TexturesAhead.svelte'
  import CardTextures from './CardTextures.svelte'
  import { useTouch } from './saveContext'
  import ThemeSwatches from './ThemeSwatches.svelte'
  import { messageOf, onMac } from '../../lib/util'

  let { row, ctx }: { row: LayoutRow; ctx: RowContext } = $props()

  const stores = useStores()
  const touch = useTouch()

  const definition = $derived(definitionOfRow(row, ctx.definitions))
  const current = $derived(rowState(row, ctx))
  // A setting the locale files do not know yet (a newer game's) shows the backend's English, not its ids (the search
  // reads the same text: `rowLabel`, `rowHint`).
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

  // DittoSR chosen while its file is not there: the game does without it.
  const noDitto = $derived(
    row.source.kind === 'setting' ? dittoMissing(row.source.key, String(current.value), stores.ditto.current) : null,
  )

  const ps5Pro = $derived(row.id === 'console' && current.value === PS5_PRO)

  // The native engine has no use for some settings, or not for the choice made, or keeps it lower on this card.
  const natively = $derived(
    stores.engine.native
      ? (nativeLack(row, current.value, definition) ??
          nativeHold(row, current.value, stores.hardware.current, ctx.config.launch.advanced))
      : null,
  )
  const engineRow = $derived(row.source.kind === 'launch' && row.source.key === 'engine' && stores.engine.native)

  /** What must be seen without asking for help: why the setting cannot be used, or what stands in its way. */
  const note = $derived(
    current.dimmed && row.off
      ? t(row.off)
      : engineRow
        ? t('native.lacks')
        : natively
          ? t(natively)
          : xefgNote
            ? t('settings.upscaling.xefg.two_times')
            : noDitto
              ? t(noDitto)
              : isLinuxNvProfile
                ? t('settings.paths.nvProfile.linux')
                : noProfile
                  ? t('settings.paths.nvProfile.not_nvidia')
                  : ps5Pro && ps5ProTooHeavy(stores.hardware.current)
                    ? t('settings.graphics.console.ps5_pro.memory')
                    : capped !== null
                      ? t('settings.paths.uiSize.capped', { pct: Math.round(capped * 100) })
                      : '',
  )
  /** What the setting does. PS5 Pro says what it is, and what else it sets. */
  const hint = $derived(
    ps5Pro
      ? t('settings.graphics.console.ps5_pro.hint', { upscaler: ps5ProUpscaler(stores.hardware.current) })
      : searchText(rowHint(row, ctx.definitions), row.hint),
  )

  /** The value as the control has it: the known default instead of "default". */
  const text = $derived(shownChoice(String(current.value), definition))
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

  const named = (option: LayoutOption): string =>
    option.label
      ? option.label === 'settings.paths.language.option.auto'
        ? t(option.label, { language: systemLanguageName() })
        : t(option.label)
      : option.value

  const upscaler = $derived(currentName(ctx.values, stores.hardware.current))
  /** The modes carry the upscaler's name: "DLSS Quality", "DLAA". */
  const withName = (choice: Choice): Choice =>
    row.id === 'upscaler_mode' && choice.value !== 'default'
      ? { ...choice, label: modeLabel(upscaler, choice.value) }
      : choice

  const choices = $derived.by((): Choice[] => {
    if (row.source.kind === 'setting') {
      const { key } = row.source
      const of = row.control === 'stepper' ? stepChoices : settingChoices
      const list = of(key, ctx.definitions, text)
        .filter((choice) => offeredWithDitto(key, choice.value, text, stores.ditto.current))
        .map(withName)
      if (hold) return list.filter((choice) => offeredUnder(hold, choice.value))
      if (!xefgTwoTimes) return list
      const why = t('settings.upscaling.xefg.two_times')
      return list.map((choice) => (pastTwoTimes(choice.value) ? { ...choice, disabled: true, title: why } : choice))
    }
    const own = (row.options ?? []).map((option) => {
      // "Game default" says which mode the game's F1 menu keeps.
      const kept = f1 !== null && option.value === 'default' ? row.options?.find((o) => o.value === f1) : undefined
      return {
        value: option.value,
        label: kept ? t('settings.f1.default_kept', { default: named(option), value: named(kept) }) : named(option),
      }
    })
    if (row.keptOptionUnit && typeof current.value === 'number' && !own.some((option) => option.value === text)) {
      own.push({ value: text, label: `${text} ${t(row.keptOptionUnit)}` })
    }
    if (row.id === 'resolution') {
      // (The native engine alone plays on a Mac, and has not all of a PC's sizes: the launcher is told of those it has.)
      const has = onMac() ? ctx.definitions.find(({ key }) => key === 'resolution')?.choices : undefined
      const sizes = own.map((choice) => choice.value).filter((size) => size !== 'default')
      const there = sizes.filter((size) => size === ctx.config.launch.resolution || (has?.includes(size) ?? true))
      return [
        ...own.filter((choice) => choice.value === 'default'),
        ...sizeChoices(there, ctx.config.launch, stores.displays.current, stores.hardware.current),
      ]
    }
    if (row.id !== 'gameDisplay') return own
    return [...own, ...displayChoices(ctx.config.launch, stores.displays.current)]
  })

  function commit(input: RowInput): void {
    commitRow(stores, row, input)
    touch(row.source.kind === 'app' && (row.source.key === 'uiSize' || row.source.key === 'minimizeWhilePlaying'))
  }

  const checked = $derived(
    row.source.kind === 'launch' && row.source.key === 'useMfgUnlocker'
      ? mfgUnlockerShown(ctx.config.launch, ctx.values)
      : typeof current.value === 'boolean'
        ? current.value
        : text === 'on',
  )

  // Sliders: the number shown while the thumb moves, and the one written when it is let go.
  let live = $state<number | null>(null)
  const range = $derived(row.range ?? { min: 0, max: 1, step: 1 })
  const sliderNow = $derived.by(() => {
    if (live !== null) return live
    return row.source.kind === 'setting' ? settingSliderValue(row, text, definition) : Number(current.value)
  })
  const fill = $derived(((sliderNow - range.min) / (range.max - range.min)) * 100)

  function release(event: Event): void {
    const value = Number((event.currentTarget as HTMLInputElement).value)
    live = null
    if (row.source.kind === 'setting') {
      commit(settingSliderText(value, definition))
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

  // The help card: what the setting does, what is advised for this PC, the default and the way back to it.

  const yesNo = (on: boolean): string => t(on ? 'settings.on' : 'settings.off')
  const THEME_DEFAULT: MessageId = 'settings.theme.sunset'

  /** The default in words; null for what has none (a folder, a button, the free text). */
  const byDefault = $derived.by((): string | null => {
    const { source } = row
    switch (source.kind) {
      case 'setting': {
        const known = knownDefault(definition)
        if (row.control === 'switch') return yesNo(known === 'on')
        if (row.control === 'slider')
          return `${t('settings.option.auto')} (${sliderText(row, settingSliderValue(row, 'default', definition))})`
        const choice = settingChoices(source.key, ctx.definitions).find((c) => c.value === (known ?? 'default'))
        return choice ? withName(choice).label : t('settings.option.auto')
      }
      case 'launch': {
        const value = ctx.defaultLaunch[source.key]
        if (row.control === 'path' || row.control === 'text') return null
        if (typeof value === 'boolean') return yesNo(value)
        if (row.control === 'switch') return yesNo(value === 'on')
        const option = row.options?.find((o) => o.value === String(value ?? ''))
        if (value === null && !option)
          return field?.placeholder ? `${field.placeholder} ${unit}` : t('settings.number.placeholder')
        return option ? named(option) : String(value)
      }
      case 'f1':
        return yesNo(onByItself(source.key))
      case 'app':
        if (source.key === 'theme') return t(THEME_DEFAULT)
        if (source.key === 'minimizeWhilePlaying') return yesNo(minimizesByDefault())
        if (source.key === 'countPlays') return yesNo(true)
        return named(row.options?.[0] ?? { value: '' })
      default:
        return null
    }
  })

  function reset(): void {
    const { source } = row
    if (source.kind === 'setting') commit('default')
    else if (source.kind === 'f1') commit(onByItself(source.key))
    else if (source.kind === 'launch') commit(ctx.defaultLaunch[source.key])
    else if (source.kind === 'app') {
      const values: Record<typeof source.key, RowInput> = {
        language: '',
        theme: 'sunset',
        uiSize: 'auto',
        minimizeWhilePlaying: minimizesByDefault(),
        countPlays: true,
      }
      commit(values[source.key])
    }
  }

  const advice = $derived(
    rowAdvice(row.id, recommendedSetup(stores.hardware.current), stores.settings.config, stores.settings.values),
  )
  /** (No size that is not offered: a MacBook's, with the game on the screen beside it.) */
  const advised = $derived(
    row.id === 'resolution' && !choices.some((choice) => choice.value === advice) ? null : advice,
  )
  const computed = $derived(
    row.id === 'upscaler_mode' && !current.dimmed
      ? renderSize(ctx.config.launch.resolution, text, settingValue(stores.settings.values, 'upscaler'))
      : null,
  )

  const help = (): Help => ({
    title: label,
    text: hint,
    facts: [
      ...(computed ? [{ label: t('settings.help.render_size'), value: `${computed[0]} × ${computed[1]}` }] : []),
      ...(advised !== null
        ? [
            {
              label: t('settings.help.advised'),
              value: row.id === 'upscaler_mode' ? modeLabel(upscaler, advised) : advisedLabel(row.id, advised),
            },
          ]
        : []),
    ],
    byDefault,
    reset: current.isDefault || byDefault === null ? null : reset,
  })
</script>

<Row
  id={row.id}
  {label}
  {help}
  {note}
  changed={!current.isDefault}
  dimmed={current.dimmed}
  wide={row.control === 'text' || row.control === 'path'}
>
  {#if row.control === 'segmented'}
    <Segmented {label} options={choices} value={text} onchange={(value) => commit(value)} />
  {:else if row.control === 'stepper'}
    <Stepper
      {label}
      options={choices}
      value={text}
      fromAuto={stepFromAuto(choices, definition)}
      onchange={(value) => commit(value)}
    />
  {:else if row.control === 'select'}
    <Select {label} options={choices} value={text} onchange={(value) => commit(value)} />
  {:else if row.control === 'switch'}
    <Switch {label} {checked} onchange={(value) => commit(value)} />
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
    {:else if row.source.kind === 'action' && row.source.key === 'clearNative'}
      <ClearCacheButton native />
    {:else if row.source.kind === 'action' && row.source.key === 'shortcuts'}
      <ShortcutsButton />
    {:else if row.source.kind === 'action' && row.source.key === 'playtime'}
      <PlaytimeButton />
    {:else if row.source.kind === 'action' && row.source.key === 'givenZip'}
      <GivenZipButton />
    {:else}
      <Button
        variant="ghost"
        small
        disabled={noProfile}
        describedby={noProfile ? `note-${row.id}` : undefined}
        onclick={() => void applyProfile()}
      >
        <span aria-hidden="true">{t('settings.apply')}</span>
        <span class="sr">{t('settings.apply')} {label}</span>
      </Button>
    {/if}
  {/if}
  {#snippet foot()}
    {#if row.id === 'texturesAhead'}<TexturesAhead />{/if}
    {#if row.id === 'cardTextures'}<CardTextures />{/if}
    {#if row.id === 'givenZip' && !stores.knowsPlaces}
      <p class="note">{t('update.error.no_places')}</p>
    {/if}
    {#if wrongParts.length > 0}
      <p class="wrong">{t('settings.advanced.raw.wrong', { parts: wrongParts.join('; ') })}</p>
    {/if}
  {/snippet}
</Row>

<style>
  .note {
    font-size: var(--fs-hint);
    color: var(--mute);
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
