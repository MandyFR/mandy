<script lang="ts">
  import { onMount, tick } from 'svelte'
  import type { BenchmarkOverview, BenchmarkRun, BenchmarkSummary, BenchmarkVariant } from '../../lib/backend/types'
  import { LOCALES, i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import { messageOf, onMac } from '../../lib/util'

  import PageTitle from '../PageTitle.svelte'
  import virageIcon from '../../assets/logo/virage-icon.png'
  import Select from '../../lib/ui/Select.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import { choiceLabel } from '../../lib/state/playView'
  import { graphicsPreset } from '../../lib/settings/profile'
  import { renderReport } from './report'
  import { versionName } from '../../lib/version'

  const { commands, settings, setup, motion, prepare, run } = useStores()
  async function openVirage(): Promise<void> {
    try {
      await commands.openLink('virage')
    } catch (reason) {
      error = messageOf(reason)
    }
  }

  const tracks = [
    'virage-reference',
    'atlantic',
    'atlantic-day-night',
    'abismo-key-road',
    'vice-city-downtown-1',
    'atlantic-coast',
    'port-gellhorn-road',
    'jason-house',
    'fast-drive',
    'emerald-spring',
  ]
  const fields: { key: keyof BenchmarkVariant; label: MessageId; choices: string[] }[] = [
    {
      key: 'resolution',
      label: 'benchmark.resolution',
      choices: ['1280x720', '1664x936', '1920x1080', '2560x1440', '3440x1440', '5120x1440', '3840x2160'],
    },
    { key: 'profile', label: 'benchmark.profile', choices: ['series-s', 'series-x', 'ps5-pro'] },
    { key: 'upscaler', label: 'benchmark.upscaler', choices: ['off', 'dlss', 'fsr'] },
    {
      key: 'upscalerMode',
      label: 'benchmark.mode',
      choices: ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'],
    },
    {
      key: 'textureDetail',
      label: 'benchmark.textures',
      choices: ['default', 'full', '1 level down', '2 levels down'],
    },
  ]
  const savedFields: [string, MessageId][] = [
    ['engine', 'settings.paths.section.engine'],
    ['resolution', 'benchmark.resolution'],
    ['profile', 'benchmark.profile'],
    ['upscaler', 'benchmark.upscaler'],
    ['upscaler_mode', 'benchmark.mode'],
    ['texture_detail', 'benchmark.textures'],
    ['frame_rate', 'benchmark.cap'],
    ['reflex', 'benchmark.reflex'],
    ['dlss_preset', 'benchmark.dlssPreset'],
    ['hdr', 'benchmark.hdr'],
  ]
  const statusLabels: Record<string, MessageId> = {
    running: 'benchmark.running',
    complete: 'benchmark.complete',
    failed: 'benchmark.failed',
    contaminated: 'benchmark.contaminated',
    cancelled: 'benchmark.cancelled',
    interrupted: 'benchmark.interrupted',
  }

  /** A Mac flies PortWatch's track alone: VIrage's own runner, which flies the others and compares, needs Windows. */
  const onlyPortWatch = onMac()

  let track = $state('virage-reference')
  /** Which board of PortWatch the track is flown for: its preset says everything else. */
  let board = $state<'off' | 'series-x' | 'series-s'>(onMac() ? 'series-s' : 'off')
  let length = $state<'full' | 'short'>('full')
  let repeats = $state(1)
  let warmup = $state(false)
  let uncapped = $state(true)
  let variants = $state<BenchmarkVariant[]>([])
  let openVariant = $state<BenchmarkVariant | 'default' | undefined>()
  const variantPanelPrefix = $props.id()
  let comparisonScroll = $state<HTMLDivElement>()
  let history = $state<BenchmarkOverview>({ active: false, runs: [] })
  let pending = $state(false)
  let stopping = $state(false)
  let error = $state('')
  let selected = $state<string[]>([])
  let exporting = $state(false)
  let reportStatus = $state('')
  let reportError = $state('')
  /** The run whose frame times were saved last, or could not be. */
  let framesSaved = $state<{ id: string; error: string } | undefined>()
  let report = $state<{ blob: Blob; canvas: HTMLCanvasElement } | undefined>()
  const maxSelection = 3
  let showWarmup = $state(false)
  let detail = $state('')
  const active = $derived(pending || history.active)
  const canStart = $derived(!setup.needsSetup && !run.active && prepare.state === 'prepared')
  const baseline = $derived({
    ...settings.values,
    profile: graphicsPreset(settings.config.launch, settings.values),
    resolution: settings.config.launch.resolution,
  } as Record<string, string | undefined>)

  function displayValue(key: string, value: string): string {
    if (key === 'profile') {
      return { 'series-s': 'Series S', 'series-x': 'Series X', 'ps5-pro': 'PS5 Pro' }[value] ?? value
    }
    if (key === 'engine') {
      return t(value === 'native' ? 'settings.paths.engine.option.native' : 'settings.paths.engine.option.usual')
    }
    return choiceLabel(key, value, value === 'default' ? t('benchmark.defaultValue') : undefined)
  }

  function snake(key: string): string {
    return key.replace(/[A-Z]/g, (letter) => '_' + letter.toLowerCase())
  }

  /** What a configuration runs with: a variant's "current" choices read as the current settings. */
  function variantSummary(variant?: BenchmarkVariant): string {
    const value = (key: keyof BenchmarkVariant) =>
      variant && variant[key] !== 'current' ? variant[key] : (baseline[snake(key)] ?? 'default')
    return fields
      .flatMap(({ key }) =>
        key === 'upscalerMode' && value('upscaler') === 'off' ? [] : [displayValue(snake(key), value(key))],
      )
      .join(' · ')
  }
  const selectedRuns = $derived(selected.flatMap((id) => history.runs.find((run) => run.id === id) ?? []))
  const first = $derived(selectedRuns[0])
  const latestBatch = $derived(history.runs.find((run) => !run.warmup)?.batch)
  const latest = $derived(history.runs.filter(comparable).filter((run) => run.batch === latestBatch))
  const visible = $derived(history.runs.filter((run) => showWarmup || !run.warmup))
  const number = $derived(new Intl.NumberFormat(LOCALES[i18n.lang], { maximumFractionDigits: 2 }))
  const date = $derived(new Intl.DateTimeFormat(LOCALES[i18n.lang], { dateStyle: 'short', timeStyle: 'short' }))

  async function refresh(): Promise<void> {
    try {
      history = await commands.benchmarkHistory()
      if (!history.active) stopping = false
    } catch (reason) {
      error = messageOf(reason)
    }
  }

  onMount(() => {
    void refresh()
    void prepare.refresh()
    const timer = setInterval(() => {
      if (active) void refresh()
    }, 2500)
    return () => clearInterval(timer)
  })

  async function addVariant(): Promise<void> {
    variants.push({
      resolution: 'current',
      profile: 'current',
      upscaler: 'current',
      upscalerMode: 'current',
      textureDetail: 'current',
    })
    openVariant = variants.at(-1)
    await revealVariant(variants.length - 1)
  }

  async function revealVariant(index: number): Promise<void> {
    await tick()
    const region = comparisonScroll
    const panel = document.getElementById(`${variantPanelPrefix}-variant-${index}`)
    const row = panel?.parentElement
    if (region && row) {
      const top = row.getBoundingClientRect().top - region.getBoundingClientRect().top
      region.scrollTop += top
    }
  }

  async function start(): Promise<void> {
    if (!canStart || active) return
    pending = true
    error = ''
    try {
      await commands.startBenchmark($state.snapshot(settings.config), {
        track,
        repeats,
        warmup,
        uncapped,
        note: '',
        variants: board === 'off' ? $state.snapshot(variants) : [],
        portwatch: board === 'off' ? null : board,
        short: board !== 'off' && length === 'short',
      })
    } catch (reason) {
      error = messageOf(reason)
    } finally {
      pending = false
      await refresh()
    }
  }

  async function stop(): Promise<void> {
    stopping = true
    try {
      await commands.stopBenchmark()
    } catch (reason) {
      stopping = false
      error = messageOf(reason)
    }
  }

  function comparable(run: BenchmarkRun): run is BenchmarkRun & { summary: BenchmarkSummary } {
    return run.status === 'complete' && !run.warmup && !!run.trackHash && run.summary !== null
  }

  /** VIrage times the engine's frames since 1.0, and timed the presented ones before: the two do not compare. */
  function timedBefore1(run: BenchmarkRun): boolean {
    return run.virage.startsWith('0.')
  }

  function sameTrack(first: BenchmarkRun, run: BenchmarkRun): boolean {
    return first.trackHash === run.trackHash && timedBefore1(first) === timedBefore1(run)
  }

  function toggle(run: BenchmarkRun): void {
    if (selected.includes(run.id)) selected = selected.filter((id) => id !== run.id)
    else if (selected.length < maxSelection) selected = [...selected, run.id]
  }

  /** A report shows one to three finished runs of the same track, never two tracks. */
  const reportRuns = $derived.by(() => {
    const runs = selectedRuns.filter(comparable)
    const first = runs[0]
    return first &&
      runs.length >= 1 &&
      runs.length === selectedRuns.length &&
      runs.every((run) => sameTrack(first, run))
      ? runs
      : undefined
  })

  async function generateReport(): Promise<void> {
    const runs = reportRuns
    if (!runs || exporting) return
    exporting = true
    reportStatus = ''
    reportError = ''
    try {
      const rendered = renderReport(runs, {
        metrics: [t('benchmark.chartMean'), t('benchmark.chartP95'), t('benchmark.chartP99')],
        name: (run) => variantName(run.variant) + ' · ' + run.repeat,
        number: (value) => number.format(value),
        settings: (run) =>
          savedFields
            .slice(0, 7)
            .map(
              ([key, label]) =>
                `${t(label)}${i18n.lang === 'fr' ? '\u00a0: ' : ': '}${displayValue(key, run.settings[key] ?? 'default')}`,
            ),
      })
      closeReport()
      report = await rendered
    } catch (reason) {
      reportError = messageOf(reason)
    } finally {
      exporting = false
    }
  }

  /** Shows the report's own canvas: the page's CSP has no blob: images. */
  function showCanvas(node: HTMLElement, canvas: HTMLCanvasElement) {
    node.replaceChildren(canvas)
    return { update: (next: HTMLCanvasElement) => node.replaceChildren(next) }
  }

  /** Lifts the dialog over the whole window, top bar included. */
  function toBody(node: HTMLElement) {
    document.body.appendChild(node)
    return { destroy: () => node.remove() }
  }

  function closeReport(): void {
    report = undefined
    reportStatus = ''
    reportError = ''
  }

  async function copyReport(): Promise<void> {
    if (!report) return
    reportStatus = ''
    reportError = ''
    try {
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': report.blob })])
      reportStatus = t('benchmark.reportCopied')
    } catch (reason) {
      reportError = messageOf(reason)
    }
  }

  async function saveReport(): Promise<void> {
    if (!report) return
    reportStatus = ''
    reportError = ''
    try {
      const bytes = new Uint8Array(await report.blob.arrayBuffer())
      await commands.saveBenchmarkReport(Array.from(bytes))
    } catch (reason) {
      reportError = messageOf(reason)
    }
  }

  /** What PortWatch's test report asks for: 1440p upscaled to 4K. (A benchmark never has generated frames.) */
  function asPortWatchWants(run: BenchmarkRun): boolean {
    const mode = run.settings['upscaler'] === 'xess' ? 'ultra quality' : 'quality'
    return (
      run.settings['resolution'] === '3840x2160' &&
      run.settings['upscaler'] !== 'off' &&
      run.settings['upscaler_mode'] === mode
    )
  }

  /** A finished run with its frame times: also one with other programs at work, whose frames were measured all the same. */
  function hasFrames(run: BenchmarkRun): boolean {
    return ['complete', 'contaminated'].includes(run.status) && !run.warmup && run.percentiles !== null
  }

  /** PortWatch counts a log from a minute on: some tracks fly for less. */
  const PORTWATCH_SECONDS = 60

  async function saveFrames(run: BenchmarkRun): Promise<void> {
    framesSaved = undefined
    try {
      if (await commands.saveBenchmarkFrames(run.id)) framesSaved = { id: run.id, error: '' }
    } catch (reason) {
      framesSaved = { id: run.id, error: messageOf(reason) }
    }
  }

  function selectable(run: BenchmarkRun): boolean {
    return (
      selected.includes(run.id) ||
      (comparable(run) &&
        selected.length < maxSelection &&
        (selectedRuns[0] === undefined || sameTrack(selectedRuns[0], run)))
    )
  }

  function unavailableReason(run: BenchmarkRun): string {
    if (!comparable(run)) return t('benchmark.notComparable')
    if (selected.length >= maxSelection) return t('benchmark.selectionFull')
    return t(
      selectedRuns.some((other) => other.trackHash !== run.trackHash)
        ? 'benchmark.otherTrack'
        : 'benchmark.otherVersion',
    )
  }

  function variantName(index: number): string {
    return index === 0 ? t('benchmark.current') : t('benchmark.variant', { index })
  }

  function mean(values: number[]): number {
    return values.reduce((sum, value) => sum + value, 0) / values.length
  }

  /** The mean of a figure that every run has; null where one lacks it. */
  function meanOfAll(values: (number | null)[]): number | null {
    const known = values.filter((value) => value !== null)
    return known.length === values.length ? mean(known) : null
  }

  function figure(value: number | null | undefined): string {
    return value === null || value === undefined ? '—' : number.format(value)
  }

  function aggregate(rows: (BenchmarkRun & { summary: BenchmarkSummary })[]) {
    const fps = rows.map((run) => run.summary.fps_mean)
    return {
      count: rows.length,
      fps: mean(fps),
      p95: meanOfAll(rows.map((run) => run.summary.frametime_p95_ms)),
      p99: meanOfAll(rows.map((run) => run.summary.frametime_p99_ms)),
    }
  }

  const latestGroups = $derived(
    [...new Set(latest.map((run) => run.variant))]
      .sort((a, b) => a - b)
      .map((id) => ({
        id,
        result: aggregate(latest.filter((run) => run.variant === id)),
      })),
  )
</script>

<div class="head">
  <div class="identity">
    <button type="button" class="brand" aria-label="VIrage 1.1.2 · GitHub · GPLv3+" onclick={openVirage}>
      <img src={virageIcon} alt="" width="58" height="58" />
    </button>
    <div class="title">
      <PageTitle text={t('benchmark.title')} animate={motion.animate} />
      <p>
        <a
          href="https://github.com/VIrage-bench/VIrage"
          onclick={(event) => {
            event.preventDefault()
            void openVirage()
          }}
        >
          VIrage 1.1.2 · The VIrage Team · GPLv3+
        </a>
      </p>
    </div>
  </div>
  {#if active}
    <span role="status">{t(stopping ? 'benchmark.stopping' : 'benchmark.running')}</span>
    <Button variant="ghost" disabled={stopping} onclick={() => void stop()}>{t('benchmark.stop')}</Button>
  {:else}
    <Button variant="primary" disabled={!canStart} onclick={() => void start()}>{t('benchmark.start')}</Button>
  {/if}
</div>
<div class="benchmark">
  {#if setup.needsSetup}<p class="error">{t('benchmark.setup')}</p>{/if}
  {#if !setup.needsSetup && prepare.state !== 'prepared'}
    <p role="status">{t('benchmark.prepareShaders')}</p>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="columns" class:alone={onlyPortWatch}>
    <section class="panel">
      <h2>{t('benchmark.runOptions')}</h2>
      <fieldset disabled={active}>
        <div class="row">
          {t('benchmark.portwatchTrack')}
          <Segmented
            label={t('benchmark.portwatchTrack')}
            options={[
              ...(onlyPortWatch ? [] : [{ value: 'off', label: t('benchmark.portwatchOff') }]),
              { value: 'series-x', label: 'Series X' },
              { value: 'series-s', label: 'Series S' },
            ]}
            value={board}
            onchange={(value) => (board = value as typeof board)}
          />
        </div>
        {#if board !== 'off'}
          <div class="row">
            {t('benchmark.portwatchLength')}
            <Segmented
              label={t('benchmark.portwatchLength')}
              options={[
                { value: 'full', label: t('benchmark.portwatchFull') },
                { value: 'short', label: t('benchmark.portwatchDowntown') },
              ]}
              value={length}
              onchange={(value) => (length = value as typeof length)}
            />
          </div>
          <p>{t(length === 'short' ? 'benchmark.portwatchDowntownAbout' : 'benchmark.portwatchTrackAbout')}</p>
        {/if}
      </fieldset>
      {#if !onlyPortWatch}
        <fieldset disabled={active || board !== 'off'}>
          <div class="row">
            {t('benchmark.track')}
            <Select
              label={t('benchmark.track')}
              value={track}
              onchange={(value) => (track = value)}
              options={tracks.map((value) => ({
                value,
                label:
                  value === 'virage-reference'
                    ? 'VIrage Reference'
                    : value
                        .split('-')
                        .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
                        .join(' '),
              }))}
            />
          </div>
          <div class="row">
            {t('benchmark.repeats')}
            <Segmented
              label={t('benchmark.repeats')}
              options={['1', '3', '5'].map((value) => ({ value, label: value }))}
              value={String(repeats)}
              onchange={(value) => (repeats = Number(value))}
            />
          </div>
          <div class="row">
            {t('benchmark.warmup')}
            <Switch label={t('benchmark.warmup')} checked={warmup} onchange={(value) => (warmup = value)} />
          </div>
          <div class="row">
            {t('benchmark.uncapped')}
            <Switch label={t('benchmark.uncapped')} checked={uncapped} onchange={(value) => (uncapped = value)} />
          </div>
        </fieldset>
      {/if}
    </section>
    {#if !onlyPortWatch}
      <section class="panel comparison">
        <h2>{t('benchmark.comparisonMode')}</h2>
        <div class="comparison-scroll" bind:this={comparisonScroll}>
          <p>{t('benchmark.configHelp')}</p>
          <div class="variant">
            <div class="heading">
              <h3>
                <button
                  type="button"
                  class="variant-toggle"
                  aria-expanded={openVariant === 'default'}
                  aria-controls={`${variantPanelPrefix}-baseline`}
                  onclick={() => (openVariant = openVariant === 'default' ? undefined : 'default')}
                >
                  <svg class="variant-chevron" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" /></svg>
                  {t('benchmark.defaultMode')}
                  <span class="summary" title={variantSummary()}>{variantSummary()}</span>
                </button>
              </h3>
            </div>
            <dl class="variant-body" id={`${variantPanelPrefix}-baseline`} hidden={openVariant !== 'default'}>
              {#each fields as field (field.key)}
                {@const key = field.key.replace(/[A-Z]/g, (letter) => '_' + letter.toLowerCase())}
                {#if field.key !== 'upscalerMode' || baseline.upscaler !== 'off'}
                  <dt>{t(field.label)}</dt>
                  <dd>{displayValue(key, baseline[key] ?? 'default')}</dd>
                {/if}
              {/each}
            </dl>
          </div>
          {#each variants as variant, index (variant)}
            {@const expanded = openVariant === variant}
            {@const panelId = `${variantPanelPrefix}-variant-${index}`}
            <div class="variant">
              <div class="heading">
                <h3>
                  <button
                    type="button"
                    class="variant-toggle"
                    aria-expanded={expanded}
                    aria-controls={panelId}
                    onclick={() => {
                      openVariant = expanded ? undefined : variant
                      if (!expanded) void revealVariant(index)
                    }}
                  >
                    <svg class="variant-chevron" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" /></svg>
                    {variantName(index + 1)}
                    <span class="summary" title={variantSummary(variant)}>{variantSummary(variant)}</span>
                  </button>
                </h3>
                <Button
                  small
                  variant="ghost"
                  disabled={active}
                  onclick={() => {
                    if (expanded) openVariant = undefined
                    variants.splice(index, 1)
                  }}
                >
                  {t('benchmark.remove')}
                </Button>
              </div>
              <fieldset class="variant-body" id={panelId} hidden={!expanded} disabled={active}>
                {#each fields as field (field.key)}
                  {@const key = field.key.replace(/[A-Z]/g, (letter) => '_' + letter.toLowerCase())}
                  {#if field.key !== 'upscalerMode' || variant.upscaler !== 'off'}
                    <div class="row">
                      {t(field.label)}
                      <Select
                        label={t(field.label)}
                        value={variant[field.key]}
                        onchange={(value) => (variant[field.key] = value)}
                        options={[
                          { value: 'current', label: t('benchmark.currentValue') },
                          ...field.choices.map((value) => ({
                            value,
                            label: displayValue(key, value),
                          })),
                        ]}
                      />
                    </div>
                  {/if}
                {/each}
              </fieldset>
            </div>
          {/each}
        </div>
        <div class="add">
          <Button variant="ghost" disabled={active || variants.length >= 3} onclick={() => void addVariant()}>
            {t('benchmark.add')}
          </Button>
        </div>
      </section>
    {/if}
  </div>
  {#if latestGroups.length}
    <section class="panel">
      <h2>{t('benchmark.latest')}</h2>
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.configuration')}</th><th>{t('benchmark.repeats')}</th><th>FPS</th><th>p95 (ms)</th><th>
                p99 (ms)
              </th>
            </tr>
          </thead>
          <tbody>
            {#each latestGroups as { id, result } (id)}
              <tr>
                <th scope="row">{variantName(id)}</th><td>{result.count}</td>
                <td>{number.format(result.fps)}</td>
                <td>{figure(result.p95)}</td><td>{figure(result.p99)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}

  <section class="panel">
    <div class="heading">
      <h2>{t('benchmark.history')}</h2>
      <div class="check">
        {t('benchmark.showWarmup')}<Switch
          label={t('benchmark.showWarmup')}
          checked={showWarmup}
          onchange={(value) => (showWarmup = value)}
        />
      </div>
    </div>
    {#if visible.length}
      <p>{t('benchmark.select')}</p>
      <div class="table-wrap history-scroll">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.compare')}</th><th>{t('benchmark.date')}</th><th>{t('benchmark.track')}</th>
              <th>{t('benchmark.configuration')}</th><th>{t('benchmark.status')}</th><th>FPS</th><th>
                {t('benchmark.details')}
              </th>
            </tr>
          </thead>
          <tbody>
            {#each visible as run (run.id)}
              {@const checked = selected.includes(run.id)}
              {@const open = detail === run.id}
              <tr class:picked={checked} class:locked={!selectable(run)}>
                <td>
                  <button
                    type="button"
                    role="checkbox"
                    class="pick"
                    aria-checked={checked}
                    aria-label={date.format(run.started * 1000) + ' · ' + variantName(run.variant)}
                    title={selectable(run) ? undefined : unavailableReason(run)}
                    disabled={!selectable(run)}
                    onclick={() => toggle(run)}
                  >
                    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.2l2.4 2.4 4.6-5" /></svg>
                  </button>
                </td>
                <td>{date.format(run.started * 1000)}</td><td>{run.track}</td>
                <td>
                  {variantName(run.variant)} · {run.warmup ? t('benchmark.warmup') : run.repeat}{run.settings[
                    'engine'
                  ] === 'native'
                    ? ' · ' + displayValue('engine', 'native')
                    : ''}
                </td>
                <td>{t(statusLabels[run.status] ?? 'benchmark.interrupted')}</td>
                <td>{run.summary ? number.format(run.summary.fps_mean) : '—'}</td>
                <td>
                  <button
                    type="button"
                    class="variant-toggle detail-toggle"
                    aria-expanded={open}
                    aria-controls={`${variantPanelPrefix}-run-${run.id}`}
                    onclick={() => (detail = open ? '' : run.id)}
                  >
                    <svg class="variant-chevron" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 4l4 4 4-4" /></svg>
                    {t('benchmark.details')}
                  </button>
                </td>
              </tr>
              {#if open}
                <tr class="run-detail" id={`${variantPanelPrefix}-run-${run.id}`}>
                  <td colspan="7">
                    <div class="variant-body">
                      <p>
                        {run.adapter ?? t('benchmark.unknownAdapter')} · Mandy {versionName(run.mandy)} · VIrage {run.virage}
                      </p>
                      {#if run.duration !== null}<p>{t('benchmark.duration', { seconds: run.duration })}</p>{/if}
                      {#if run.note}<p>{run.note}</p>{/if}
                      {#if run.message}<p class:error={run.status !== 'complete'}>{run.message}</p>{/if}
                      <dl>
                        {#each savedFields as [key, label] (key)}
                          <dt>{t(label)}</dt>
                          <dd>{run.settings[key] ? displayValue(key, run.settings[key]) : '—'}</dd>
                        {/each}
                      </dl>
                      {#if run.passes.length}
                        <table>
                          <thead>
                            <tr><th>{t('benchmark.track')}</th><th>FPS</th><th>p95 (ms)</th><th>p99 (ms)</th></tr>
                          </thead>
                          <tbody>
                            {#each run.passes as pass, index (index)}
                              <tr>
                                <th scope="row">{pass.name}</th>
                                <td>{pass.summary ? number.format(pass.summary.fps_mean) : '—'}</td>
                                <td>{figure(pass.summary?.frametime_p95_ms)}</td>
                                <td>{figure(pass.summary?.frametime_p99_ms)}</td>
                              </tr>
                            {/each}
                          </tbody>
                        </table>
                      {/if}
                      {#if hasFrames(run)}
                        {@const short = (run.summary?.duration_s ?? 0) < PORTWATCH_SECONDS}
                        <p>
                          {t('benchmark.portwatchAbout')}
                          {#if short}
                            {t('benchmark.portwatchShort')}
                          {:else if !asPortWatchWants(run)}
                            {t('benchmark.portwatchSettings')}
                          {/if}
                        </p>
                        <Button variant="ghost" small disabled={short} onclick={() => void saveFrames(run)}>
                          {t('benchmark.portwatch')}
                        </Button>
                        {#if framesSaved?.id === run.id}
                          <p class={framesSaved.error ? 'error' : undefined} role="status">
                            {framesSaved.error || t('benchmark.portwatchSaved')}
                          </p>
                        {/if}
                      {/if}
                    </div>
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
      {#if reportError && !report}<p class="error" role="alert">{reportError}</p>{/if}
      <div class="report-actions">
        {#if !reportRuns}
          <span class="report-hint" id={`${variantPanelPrefix}-report-hint`}>{t('benchmark.reportNeedsRuns')}</span>
        {/if}
        <Button
          variant="primary"
          small
          disabled={exporting || !reportRuns}
          describedby={reportRuns ? undefined : `${variantPanelPrefix}-report-hint`}
          onclick={() => void generateReport()}
        >
          {t('benchmark.reportGenerate')}
        </Button>
      </div>
    {:else}
      <p>{t('benchmark.empty')}</p>
    {/if}
  </section>

  {#if first && selectedRuns.length >= 2}
    <section class="panel">
      <h2>{t('benchmark.compare')}</h2>
      {#if selectedRuns.some((run) => !run.adapter || run.adapter !== first.adapter || run.warmed !== first.warmed || run.virage !== first.virage)}
        <p class="error">{t('benchmark.contextDiffers')}</p>
      {/if}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.configuration')}</th>
              {#each selectedRuns as run (run.id)}
                <th>{variantName(run.variant)} · {date.format(run.started * 1000)}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each [['FPS', 'fps_mean'], ['p95 (ms)', 'frametime_p95_ms'], ['p99 (ms)', 'frametime_p99_ms']] as [label, key] (key)}
              <tr>
                <th scope="row">{label}</th>
                {#each selectedRuns as run (run.id)}
                  {@const value = run.summary?.[key as keyof BenchmarkSummary]}
                  <td>{figure(value)}</td>
                {/each}
              </tr>
            {/each}
            <tr>
              <th scope="row">{t('benchmark.delta')}</th>
              {#each selectedRuns as run, index (run.id)}
                <td>
                  {index === 0 || !first.summary || !run.summary
                    ? '—'
                    : `${number.format((run.summary.fps_mean / first.summary.fps_mean - 1) * 100)} %`}
                </td>
              {/each}
            </tr>
            {#each savedFields.filter( ([key]) => selectedRuns.some((run) => run.settings[key] !== first.settings[key]) ) as [key, label] (key)}
              <tr>
                <th scope="row">{t(label)}</th>{#each selectedRuns as run (run.id)}<td>
                    {run.settings[key] ? displayValue(key, run.settings[key]) : '—'}
                  </td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</div>

{#if report}
  <div class="veil" use:toBody>
    <div class="card" role="dialog" aria-modal="true" aria-labelledby="benchmark-report-title">
      <b id="benchmark-report-title">{t('benchmark.report')}</b>
      <div class="preview" role="img" aria-label={t('benchmark.report')} use:showCanvas={report.canvas}></div>
      {#if reportStatus}<p role="status">{reportStatus}</p>{/if}
      {#if reportError}<p class="error" role="alert">{reportError}</p>{/if}
      <div class="acts">
        <Button variant="ghost" small onclick={closeReport}>{t('window.close')}</Button>
        <Button variant="ghost" small onclick={() => void copyReport()}>{t('benchmark.reportCopy')}</Button>
        <Button variant="primary" small onclick={() => void saveReport()}>{t('benchmark.reportSave')}</Button>
      </div>
    </div>
  </div>
{/if}

<style>
  .head,
  .benchmark {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
  }
  .head {
    top: var(--page-head-top);
    display: flex;
    align-items: flex-end;
    gap: 14px;
  }
  .identity {
    display: flex;
    align-items: stretch;
    gap: 14px;
    margin-right: auto;
  }
  .title p {
    margin: 5px 0 0;
    line-height: 1.15;
  }
  .title a {
    color: inherit;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .title a:is(:hover, :focus-visible) {
    color: var(--fg);
  }
  .brand {
    position: relative;
    flex: 0 0 calc(var(--fs-page-headline) * var(--lh-page-headline) + 18px + var(--fs-hint) * 1.15);
    cursor: pointer;
  }
  .brand img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    border-radius: 12px;
  }
  .benchmark {
    top: var(--page-content-top);
    bottom: var(--page-content-bottom);
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    font-size: var(--fs-row);
  }
  .columns {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;
  }
  .panel {
    min-width: 0;
    padding: 20px 24px;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  .comparison {
    position: relative;
    isolation: isolate;
    contain: size;
    display: flex;
    flex-direction: column;
    background: transparent;
    backdrop-filter: none;
  }
  .comparison::before {
    content: '';
    position: absolute;
    inset: 0;
    z-index: -1;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: inherit;
    box-shadow: var(--shadow-panel);
  }
  .comparison-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior-y: contain;
    scrollbar-gutter: stable;
    padding-right: 8px;
  }
  .benchmark::-webkit-scrollbar,
  .comparison-scroll::-webkit-scrollbar {
    width: 8px;
  }
  .benchmark::-webkit-scrollbar-thumb,
  .comparison-scroll::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .columns.alone {
    grid-template-columns: minmax(0, 1fr);
  }
  @media (max-width: 860px) {
    .columns {
      grid-template-columns: minmax(0, 1fr);
    }
    .comparison {
      height: 330px;
    }
  }
  h2 {
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
  }
  h3 {
    font-size: var(--fs-row);
    margin: 18px 0 0;
  }
  .heading,
  .row,
  .check {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .heading {
    flex-wrap: wrap;
  }
  .heading h3 {
    margin: 0;
  }
  .variant .heading h3 {
    flex: 1;
    min-width: 0;
  }
  .variant-toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 32px;
    text-align: left;
    white-space: nowrap;
  }
  .variant-chevron {
    flex: none;
    width: 12px;
    height: 12px;
    color: var(--mute);
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    fill: none;
    transform: rotate(-90deg);
    transition:
      transform var(--dur-fold-chevron) var(--ease-out),
      color var(--dur-button) ease;
  }
  .variant-toggle:hover .variant-chevron,
  .variant-toggle[aria-expanded='true'] .variant-chevron {
    color: var(--fg);
  }
  .variant-toggle[aria-expanded='true'] .variant-chevron {
    transform: rotate(0deg);
  }
  .variant-body:not([hidden]) {
    animation: variant-in var(--dur-fold-rows) var(--ease-out) backwards;
  }
  @keyframes variant-in {
    from {
      opacity: 0;
      transform: translateY(-6px);
    }
  }
  :global(:root[data-motion='off']) .variant-chevron {
    transition: none;
  }
  :global(:root[data-motion='off']) .variant-body {
    animation: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .variant-chevron {
      transition: none;
    }
    .variant-body {
      animation: none;
    }
  }
  .variant [hidden] {
    display: none;
  }
  .row {
    min-height: 53px;
    font-weight: var(--fw-semi);
    padding: 8px 0;
    flex-wrap: wrap;
  }
  .row + .row,
  .variant,
  .add {
    border-top: 1px solid var(--line);
  }
  fieldset {
    border: 0;
    padding: 0;
    margin: 6px 0 0;
    min-width: 0;
  }
  .variant {
    padding-top: 6px;
    margin-top: 6px;
  }
  .add {
    padding-top: 16px;
    margin-top: 16px;
  }
  p,
  .check {
    color: var(--mute);
    font-size: var(--fs-hint);
    line-height: 1.5;
  }
  p {
    margin-top: 9px;
    overflow-wrap: anywhere;
  }
  .summary {
    color: var(--mute);
    font-size: var(--fs-hint);
    font-weight: normal;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .table-wrap {
    overflow: auto;
  }
  .report-hint {
    color: var(--mute);
    font-size: var(--fs-hint);
  }
  .report-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  .history-scroll {
    max-height: 340px;
    overflow-y: auto;
    overscroll-behavior-y: contain;
    scrollbar-gutter: stable;
  }
  .history-scroll thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
  }
  .history-scroll::-webkit-scrollbar {
    width: 8px;
  }
  .history-scroll::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  .pick {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border-radius: 8px;
    background: var(--ui-switch-off);
    cursor: pointer;
    transition: background-color var(--dur-switch-bg) ease;
  }
  .pick svg {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: var(--ink);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0;
  }
  .pick[aria-checked='true'] {
    background: var(--cream);
  }
  .pick[aria-checked='true'] svg {
    opacity: 1;
  }
  .pick:not(:disabled):hover {
    box-shadow: inset 0 0 0 1px var(--fg);
  }
  /* A run that cannot be compared: an empty ring crossed by a bar, and the row dimmed. */
  .pick:disabled {
    position: relative;
    background: transparent;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--mute);
    width: 16px;
    height: 16px;
    margin-left: 5px;
    cursor: not-allowed;
  }
  .pick:disabled::after {
    content: '';
    position: absolute;
    width: 11px;
    height: 1.5px;
    border-radius: 1px;
    background: var(--mute);
    transform: rotate(-45deg);
  }
  .locked > td:not(:first-child, :last-child) {
    color: var(--mute);
  }
  .detail-toggle {
    width: auto;
    min-height: 0;
  }
  .run-detail td {
    padding: 4px 8px 16px 38px;
  }
  .run-detail:hover {
    background: none;
  }
  .veil {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.35);
    /* The card goes by the veil, which fills the frame: vw and vh are the window's, and the frame is zoomed. */
    container-type: size;
  }
  .card {
    width: min(960px, calc(100cqw - 2 * var(--page-margin)), calc((100cqh - 170px) * 16 / 9));
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
  }
  .card b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
  }
  .preview {
    display: block;
    width: 100%;
    aspect-ratio: 16 / 9;
    margin-top: 12px;
    border-radius: 10px;
    overflow: hidden;
  }
  .preview :global(canvas) {
    display: block;
    width: 100%;
    height: 100%;
  }
  .acts {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-variant-numeric: tabular-nums;
    margin-top: 12px;
  }
  th,
  td {
    padding: 10px 8px;
    text-align: left;
    border-bottom: 1px solid var(--line);
  }
  thead {
    color: var(--mute);
    font-size: var(--fs-hint);
  }
  tbody tr:hover {
    background: var(--ui-hover);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 16px;
  }
  dt {
    color: var(--mute);
  }
  dd {
    margin: 0;
  }
  .error {
    color: var(--warn);
  }
</style>
